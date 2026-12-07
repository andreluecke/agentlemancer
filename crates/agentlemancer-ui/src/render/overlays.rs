//! Drawing the overlays and dialogs: rename, the name field, summon, prune, force-remove, confirm,
//! notices, info, the go and landing pickers, and help.

use std::path::Path;

use agentlemancer_core::domain::{
    CardId, Chamber, ChamberId, CryptId, CryptKind, HarnessKind, InertText, ListingProvenance,
    ListingState, Location, short_session_id,
};
use agentlemancer_core::git_facts::{FolderPresence, GitAnswer, Inapplicable, MergeState};
use agentlemancer_core::lexicon::{Phrase, Words};
use agentlemancer_core::plan::{Confirmation, GoChoice};
use agentlemancer_core::prune::PrunePreview;
use agentlemancer_core::tick_schedule::ElapsedMillis;
use agentlemancer_core::worktree_remove::ForceOffer;
use ratatui::Frame;
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::{Modifier, Style};
use ratatui::widgets::{Paragraph, Wrap};

use super::{
    DESIGN_WIDTH, FrameLayout, cell_width, cockpit, confirm_keys_for, detail_lines, inert, ledger,
    more_indicator, overlay_chrome, overlay_layout, truncate, wrap_words,
};
use crate::notice::Notices;
use crate::state::{
    InfoSubject, NewWorktreeStage, Overlay, PaneFocus, PruneAnswer, PruneStage, UiState,
};
use crate::theme::{
    Glyphs, Mark, RoleName, SELECTION_BLANK, SELECTION_MARKER, Structure, age_tag, display_title,
    harness_symbol,
};
use crate::view::{UiView, chamber_label, crypt_title, find_chamber, ranked_place};

/// Draws the rename overlay: which Card, its current title as dimmed read-only context, and the
/// (empty-started) edit buffer.
///
/// The current title is never part of `input` (FIX: rename overlay pre-fill) — showing it here,
/// dimmed and above the field, is what lets a user *see* the whole title before deciding whether
/// to replace it, without the sidebar's own truncated Card ever standing in for the full text.
pub(super) fn draw_rename(
    buf: &mut Buffer,
    ui: &UiState,
    card: &CardId,
    current: &str,
    input: &str,
    area: Rect,
) {
    let body = overlay_chrome(buf, area, "rename", "enter save   esc cancel", None);
    if body.height == 0 {
        return;
    }
    let bottom = body.y + body.height;
    let mut y = body.y;

    // The heading says *which* Card this is — the short id, never the raw one, exactly like
    // every other user-visible session reference; the current title gets its own line below.
    let heading = format!(
        "{} ({})",
        short_session_id(&card.session),
        card.harness.display_name()
    );
    buf.set_string(body.x, y, truncate(&heading, body.width), Style::default());
    y += 1;
    if y >= bottom {
        return;
    }

    // Read-only context, dimmed so it reads as "here is what it is now", never as part of what
    // `enter` would submit.
    buf.set_string(
        body.x,
        y,
        truncate(current, body.width),
        Style::default().fg(ui.design().theme().color(RoleName::TextDim)),
    );
    y += 1;
    if y >= bottom {
        return;
    }

    let line = format!("> {input}");
    buf.set_string(body.x, y, truncate(&line, body.width), Style::default());
}

/// Draws the name field (`n`, `ADR-0044`): the project in the title, the typed name after `> `,
/// then — below it — the refusal's reason (wrapped, in the danger colour) or, while git runs,
/// that it is creating. Foreign text (the name, git's words in a reason) is minted inert.
pub(super) fn draw_new_worktree(
    frame: &mut Frame<'_>,
    ui: &UiState,
    (project, input, stage): (&str, &str, &NewWorktreeStage),
    area: Rect,
) {
    let words = ui.words();
    let theme = ui.design().theme();
    let title = format!("{} {project}", Phrase::NewWorktreeTitle.display(words));
    let body = overlay_chrome(
        frame.buffer_mut(),
        area,
        &title,
        Phrase::NewWorktreeKeys.display(words),
        None,
    );
    if body.height == 0 {
        return;
    }
    let line = format!("> {}", inert(input));
    frame.buffer_mut().set_string(
        body.x,
        body.y,
        truncate(&line, body.width),
        Style::default(),
    );
    if body.height < 2 {
        return;
    }
    let rest = Rect::new(body.x, body.y + 1, body.width, body.height - 1);
    match stage {
        NewWorktreeStage::Editing => {}
        NewWorktreeStage::Refused(reason) => {
            let paragraph = Paragraph::new(dialog_text(reason))
                .style(Style::default().fg(theme.color(RoleName::RoleDanger)))
                .wrap(Wrap { trim: true });
            frame.render_widget(paragraph, rest);
        }
        NewWorktreeStage::Creating => {
            frame.buffer_mut().set_string(
                rest.x,
                rest.y,
                truncate(Phrase::NewWorktreeCreating.display(words), rest.width),
                Style::default().fg(theme.color(RoleName::TextDim)),
            );
        }
    }
}

/// The Harnesses Summon offers, in the fixed order the overlay cycles through.
///
/// The length `3` here is deliberate, not a shortcut: `HarnessKind::ALL` fails to compile against
/// it the moment a fourth Harness exists, so this array cannot silently go stale (H1).
const SUMMON_HARNESSES: [HarnessKind; 3] = HarnessKind::ALL;

/// Draws the Summon overlay: the chosen folder, and every Harness with the current one
/// marked.
pub(super) fn draw_summon(
    buf: &mut Buffer,
    folder: &Path,
    harness: HarnessKind,
    area: Rect,
    words: Words,
) {
    let body = overlay_chrome(
        buf,
        area,
        Phrase::SummonTitle.display(words),
        Phrase::SummonKeys.display(words),
        None,
    );
    if body.height == 0 {
        return;
    }
    let bottom = body.y + body.height;
    let mut y = body.y;

    let folder_line = inert(&folder.to_string_lossy());
    buf.set_string(
        body.x,
        y,
        truncate(&folder_line, body.width),
        Style::default(),
    );
    y += 1;

    for candidate in SUMMON_HARNESSES {
        if y >= bottom {
            break;
        }
        let prefix = if candidate == harness {
            SELECTION_MARKER
        } else {
            SELECTION_BLANK
        };
        let line = format!(
            "{prefix}{} ({})",
            harness_symbol(candidate),
            candidate.display_name()
        );
        buf.set_string(body.x, y, truncate(&line, body.width), Style::default());
        y += 1;
    }
}

/// Strips every control character except `'\n'` from text bound for a [`Paragraph`].
///
/// **Defence in depth, and the only place in this renderer that needs it.** Every other surface
/// writes through [`Buffer::set_string`](ratatui::buffer::Buffer::set_string), which drops control
/// characters itself, so a Card, a footer or a Finder row can never emit one. `Paragraph` does
/// not: it skips only zero-*width* graphemes, so a control byte in its text reaches the real
/// terminal. A QA pass (2026-08-11) proved that with a Claude Code `ai-title` carrying a raw `ESC`
/// byte — the `OSC 0` sequence inside it renamed agentlemancer's own `WezTerm` pane, persistently, and an
/// `OSC 52` would have written the user's clipboard.
///
/// The titles that carried it are scrubbed at their own boundary now
/// (`agentlemancer_agents::claude_code`), which is where the fix belongs. This is the second line: the
/// overlays also render aliases, folder paths and opencode's titles — external text, all of it,
/// arriving through paths this renderer does not own — and none of it has any business carrying a
/// control byte into a dialog.
///
/// `'\n'` survives because it is *this* renderer's own punctuation: [`draw_notices`] separates a
/// notice's summary from its detail with one, and `Paragraph` reads it as the line break it means.
fn dialog_text(text: &str) -> String {
    text.chars()
        .filter(|ch| *ch == '\n' || !ch.is_control())
        .collect()
}

/// `text`'s lines, each word-wrapped to `width` cells (a word wider than the pane hard-broken); an
/// empty line stays one empty display line.
fn wrap_text_lines(text: &str, width: u16) -> Vec<String> {
    text.split('\n')
        .flat_map(|line| {
            if line.is_empty() {
                vec![String::new()]
            } else {
                wrap_words(line, width)
            }
        })
        .collect()
}

/// The display lines of the notices list at `width` cells: every notice's summary and full
/// detail with a blank line between, then — when a sweep has run — the report of the last one,
/// every row (`ADR-0045`). With nothing degraded and no report, the one positive claim.
fn notices_page_lines(notices: &Notices, ui: &UiState, width: u16) -> Vec<String> {
    let mut lines = Vec::new();
    if notices.is_empty() {
        lines.push("nothing is degraded".to_owned());
    }
    for (index, notice) in notices.items.iter().enumerate() {
        if index > 0 {
            lines.push(String::new());
        }
        lines.extend(wrap_text_lines(&dialog_text(&notice.summary), width));
        lines.extend(wrap_text_lines(&dialog_text(&notice.detail), width));
    }
    if let Some(report) = ui.sweep_report() {
        lines.push(String::new());
        lines.extend(wrap_text_lines(
            &dialog_text(&format!("last sweep — {}", report.summary)),
            width,
        ));
        let indent = REPORT_INDENT.min(width.saturating_sub(1));
        let inner = width.saturating_sub(indent).max(1);
        for (index, row) in report.rows.iter().enumerate() {
            lines.extend(wrap_text_lines(
                &dialog_text(&format!("{}. {}", index + 1, row.name)),
                width,
            ));
            let pad = " ".repeat(usize::from(indent));
            for line in &row.lines {
                for wrapped in wrap_text_lines(&dialog_text(line), inner) {
                    lines.push(format!("{pad}{wrapped}"));
                }
            }
        }
    }
    if let Some(report) = ui.prune_report() {
        lines.push(String::new());
        lines.extend(wrap_text_lines(
            &dialog_text(&format!("last prune — {}", report.summary)),
            width,
        ));
        let indent = REPORT_INDENT.min(width.saturating_sub(1));
        let inner = width.saturating_sub(indent).max(1);
        let pad = " ".repeat(usize::from(indent));
        for line in &report.lines {
            for wrapped in wrap_text_lines(&dialog_text(line), inner) {
                lines.push(format!("{pad}{wrapped}"));
            }
        }
    }
    lines
}

/// How far a swept row's lines are indented under its name, in cells.
const REPORT_INDENT: u16 = 3;

/// The display lines of the confirmation or the notices list at `width` cells: the one geometry
/// `draw_confirm` and `draw_notices` draw and [`page_scroll_limit`] bounds the scroll with, so
/// every line — the last open pane of a hundred-row sweep included — is reachable at some scroll
/// position. Empty for every other overlay.
#[must_use]
pub fn page_display_lines(view: &UiView<'_>, ui: &UiState, width: u16) -> Vec<String> {
    match ui.overlay() {
        Overlay::Confirm(confirmation) => wrap_text_lines(
            &dialog_text(&confirmation.reason.full_in(ui.words())),
            width,
        ),
        Overlay::Notices => notices_page_lines(view.notices, ui, width),
        Overlay::ForceRemove { offer, .. } => force_page_lines(ui, offer, width),
        Overlay::Prune {
            project,
            stage: PruneStage::Preview { preview, .. },
            ..
        } => prune_page_lines(project, preview, width),
        Overlay::None
        | Overlay::Finder { .. }
        | Overlay::Rename { .. }
        | Overlay::Summon { .. }
        | Overlay::NewWorktree { .. }
        | Overlay::LandingPicker { .. }
        | Overlay::Spellbook(_)
        | Overlay::PortalPicker { .. }
        | Overlay::Help
        | Overlay::Info { .. }
        | Overlay::Prune {
            stage: PruneStage::Reading,
            ..
        }
        | Overlay::GoToPicker { .. } => Vec::new(),
    }
}

/// The largest scroll the confirmation or the notices list takes in `frame`, in display lines:
/// the offset at which its last line sits on the body's last line (`0` when everything fits). For
/// the key map (`?`) it is counted in whole entries instead, never a page starting mid-entry.
#[must_use]
pub fn page_scroll_limit(view: &UiView<'_>, ui: &UiState, frame: &FrameLayout) -> u16 {
    if matches!(ui.overlay(), Overlay::Help) {
        return help_scroll_limit(ui, frame);
    }
    let body = overlay_layout(frame.content).0;
    if body.width == 0 || body.height == 0 {
        return 0;
    }
    let page_height = match ui.overlay() {
        Overlay::ForceRemove {
            offer,
            input,
            mismatch,
        } => force_page_height(
            (offer, input, *mismatch),
            body,
            ui.design().glyphs().structure(Structure::Truncate),
        ),
        Overlay::Prune {
            project,
            stage: PruneStage::Preview { preview, .. },
            ..
        } => {
            let _ = (project, preview);
            body.height.saturating_sub(1)
        }
        _ => body.height,
    };
    if page_height == 0 {
        return 0;
    }
    let total = page_display_lines(view, ui, body.width).len();
    u16::try_from(total.saturating_sub(usize::from(page_height))).unwrap_or(u16::MAX)
}

/// The field's label in `d`'s second dialog (`ADR-0055`): the same words in both vocabularies.
const FORCE_FIELD: &str = "Type the worktree's name to delete it:";

/// How many of the basename's wrapped lines stay fixed directly above the field; the leading ones
/// of a longer name close the scrolling body instead, so the complete identity is always reachable
/// while the fixed rows can never take the whole viewport (`ADR-0055`, Q9).
const FORCE_NAME_FIXED: usize = 2;

/// The basename's wrapped lines at `width`, inert, and where the fixed ones begin.
fn force_name_lines(offer: &ForceOffer, width: u16) -> (Vec<String>, usize) {
    let lines = wrap_text_lines(&inert(offer.name()), width.max(1));
    let split = lines.len().saturating_sub(FORCE_NAME_FIXED);
    (lines, split)
}

/// The scrolling body of `d`'s second dialog at `width` cells: the offer's lines in this
/// vocabulary and glyph tier, each wrapped, then the leading lines of a basename too long to stay
/// fixed. Foreign values are inert already.
fn force_page_lines(ui: &UiState, offer: &ForceOffer, width: u16) -> Vec<String> {
    let glyphs = ui.design().glyphs();
    let mut lines: Vec<String> = offer
        .lines(ui.words(), glyphs.separator(), glyphs.dash())
        .iter()
        .flat_map(|line| wrap_text_lines(line, width.max(1)))
        .collect();
    let (name, split) = force_name_lines(offer, width);
    lines.extend(name.into_iter().take(split));
    lines
}

/// `text` cut to `width` cells keeping its **end**, which is where typing happens: the cut part is
/// replaced by one `mark` in front.
fn tail_cut(text: &str, width: u16, mark: &str) -> String {
    if cell_width(text) <= width {
        return text.to_owned();
    }
    let budget = width.saturating_sub(cell_width(mark));
    let mut kept: Vec<char> = Vec::new();
    let mut used: u16 = 0;
    for ch in text.chars().rev() {
        let mut buf = [0_u8; 4];
        let cells = cell_width(ch.encode_utf8(&mut buf));
        if used.saturating_add(cells) > budget {
            break;
        }
        used += cells;
        kept.push(ch);
    }
    kept.reverse();
    let mut line = String::from(mark);
    line.extend(kept);
    line
}

/// The fixed rows of `d`'s second dialog under its scrolling body, each with whether it is drawn
/// in the danger colour: the basename's last [`FORCE_NAME_FIXED`] lines (the rest closes the body),
/// the label with the bracketed field — on one row when it fits, else the label (wrapped) and the
/// field's own row, cut at its front so what was typed last stays visible — and, only after a
/// wrong `enter`, the sentence `type "<name>" to delete it` on one row. The count depends on the
/// width alone, never on what was typed beyond one row, so the fixed rows cannot take the whole
/// viewport.
fn force_fixed_lines(
    offer: &ForceOffer,
    input: &str,
    mismatch: bool,
    (width, mark): (u16, &str),
) -> Vec<(String, bool)> {
    let width = width.max(1);
    let (name, split) = force_name_lines(offer, width);
    let mut lines: Vec<(String, bool)> = name
        .into_iter()
        .skip(split)
        .map(|line| (line, true))
        .collect();
    let field = format!("[{}]", inert(input));
    let whole = format!("{FORCE_FIELD} {field}");
    if cell_width(&whole) <= width {
        lines.push((whole, false));
    } else {
        lines.extend(
            wrap_text_lines(FORCE_FIELD, width)
                .into_iter()
                .map(|line| (line, false)),
        );
        lines.push((tail_cut(&field, width, mark), false));
    }
    if mismatch {
        // Whole when it wraps to four rows or fewer (a 40-cell name in 40 columns takes four);
        // the name above it is complete either way.
        let sentence = format!("type \"{}\" to delete it", inert(offer.name()));
        let wrapped = wrap_text_lines(&sentence, width);
        if wrapped.len() <= 4 {
            lines.extend(wrapped.into_iter().map(|line| (line, true)));
        } else {
            lines.push((truncate(&sentence, width), true));
        }
    }
    lines
}

/// How many rows the scrolling body of `d`'s second dialog gets in `body`: what the fixed rows
/// leave.
fn force_page_height(
    (offer, input, mismatch): (&ForceOffer, &str, bool),
    body: Rect,
    mark: &str,
) -> u16 {
    let fixed = force_fixed_lines(offer, input, mismatch, (body.width, mark));
    // The body keeps one row while any row beyond the field's own is left: a dialog whose
    // warnings cannot be scrolled to is not a confirmation.
    body.height
        .saturating_sub(u16::try_from(fixed.len()).unwrap_or(u16::MAX))
        .max(1.min(body.height.saturating_sub(1)))
}

// ---- `P`'s overlay (`ADR-0056`) ---------------------------------------------------------------

/// The preview's key line (`ADR-0056`): the same words in both vocabularies, truncated like every
/// key line.
const PRUNE_KEYS: &str =
    "y yes   n/esc cancel   tab/left/right choose   enter answers the marked one";

/// The reading stage's progress words (`ADR-0056`).
const PRUNE_READING: &str = "Reading stale registrations";

/// The scrolling body of `P`'s preview at `width` cells: the question — which states the scope, one
/// repository — then each candidate's path, inert, one per line, wrapped.
fn prune_page_lines(project: &str, preview: &PrunePreview, width: u16) -> Vec<String> {
    let width = width.max(1);
    let mut lines = wrap_text_lines(
        &format!(
            "Prune stale worktree registrations in \"{}\"?",
            inert(project)
        ),
        width,
    );
    for path in preview.candidates() {
        lines.extend(wrap_text_lines(
            &format!("  {}", inert(&path.to_string_lossy())),
            width,
        ));
    }
    lines
}

/// The preview's answer buttons: `[Yes]`/`[No]` bracketed while marked, ` Yes `/` No ` otherwise, so
/// the marked answer reads with colour and bold switched off. Two spaces, Yes, four, No.
fn prune_answer_segments(answer: PruneAnswer) -> [(&'static str, bool); 4] {
    let yes = answer == PruneAnswer::Yes;
    [
        ("  ", false),
        (if yes { "[Yes]" } else { " Yes " }, yes),
        ("    ", false),
        (if yes { " No " } else { "[No]" }, !yes),
    ]
}

/// Draws `P`'s overlay (`ADR-0056`): the reading words, then the preview — the question and every
/// candidate scrolling above, the answer line fixed below the body and the key line in the chrome.
pub(super) fn draw_prune(
    frame: &mut Frame<'_>,
    ui: &UiState,
    (project, stage): (&str, &PruneStage),
    area: Rect,
) {
    let (preview, answer) = match stage {
        PruneStage::Reading => {
            let body = overlay_chrome(frame.buffer_mut(), area, "prune", "esc close", None);
            if body.height > 0 {
                frame.buffer_mut().set_stringn(
                    body.x,
                    body.y,
                    PRUNE_READING,
                    usize::from(body.width),
                    Style::default(),
                );
            }
            return;
        }
        PruneStage::Preview { preview, answer } => (preview, *answer),
    };
    let body_rect = overlay_layout(area).0;
    let lines = prune_page_lines(project, preview, body_rect.width);
    let page_height = body_rect.height.saturating_sub(1);
    let height = usize::from(page_height);
    let last = lines.len().saturating_sub(height);
    let skip = usize::from(ui.overlay_scroll()).min(last);
    let keys = if height > 0 && lines.len() > height {
        format!(
            "{PRUNE_KEYS}  {}\u{2013}{} of {}",
            skip + 1,
            (skip + height).min(lines.len()),
            lines.len()
        )
    } else {
        PRUNE_KEYS.to_owned()
    };
    let body = overlay_chrome(frame.buffer_mut(), area, "prune", &keys, None);
    if body.height == 0 {
        return;
    }
    let plain = Style::default().fg(ui.design().theme().color(RoleName::TextPrimary));
    let page = Rect::new(body.x, body.y, body.width, page_height.min(body.height));
    if page.height > 0 {
        draw_page(frame, &lines, ui.overlay_scroll(), page, plain);
    }
    let y = body.y + page.height;
    if y < body.y + body.height {
        let mut x = body.x;
        for (text, marked) in prune_answer_segments(answer) {
            let style = if marked {
                plain.add_modifier(ratatui::style::Modifier::BOLD)
            } else {
                plain
            };
            let room = usize::from(body.x + body.width - x.min(body.x + body.width));
            frame.buffer_mut().set_stringn(x, y, text, room, style);
            x = x.saturating_add(u16::try_from(text.len()).unwrap_or(0));
        }
    }
}

/// Draws `d`'s second dialog (`ADR-0055`): the danger-barred title, the offer's lines word-wrapped
/// and scrollable above, and below them — fixed, so the field never scrolls off — the full
/// basename, the label with its field and, after a wrong `enter`, the inline refusal.
pub(super) fn draw_force_remove(
    frame: &mut Frame<'_>,
    ui: &UiState,
    (offer, input, mismatch): (&ForceOffer, &str, bool),
    area: Rect,
) {
    let theme = ui.design().theme();
    let body_rect = overlay_layout(area).0;
    let lines = force_page_lines(ui, offer, body_rect.width.max(1));
    let mark = ui.design().glyphs().structure(Structure::Truncate);
    let page_height = force_page_height((offer, input, mismatch), body_rect, mark);
    let height = usize::from(page_height);
    let last = lines.len().saturating_sub(height);
    let skip = usize::from(ui.overlay_scroll()).min(last);
    let position = (height > 0 && lines.len() > height)
        .then(|| (skip + 1, (skip + height).min(lines.len()), lines.len()));
    let keys = match position {
        Some((first, last, total)) => {
            format!("enter delete   esc cancel   up/down scroll  {first}\u{2013}{last} of {total}")
        }
        None => "enter delete   esc cancel".to_owned(),
    };
    let body = overlay_chrome(frame.buffer_mut(), area, "confirm", &keys, Some(theme));
    if body.height == 0 {
        return;
    }
    let page = Rect::new(body.x, body.y, body.width, page_height.min(body.height));
    let emphasis = Style::default().fg(theme.color(RoleName::RoleDanger));
    let plain = Style::default().fg(theme.color(RoleName::TextPrimary));
    if page.height > 0 {
        draw_page(frame, &lines, ui.overlay_scroll(), page, plain);
        // The question carries the warning emphasis while it is on screen.
        if skip == 0 {
            frame
                .buffer_mut()
                .set_style(Rect::new(page.x, page.y, page.width, 1), emphasis);
        }
    }
    let fixed = force_fixed_lines(offer, input, mismatch, (body.width, mark));
    // When even the fixed rows do not fit, the label and field (the bottom) win over the name.
    let drop = fixed
        .len()
        .saturating_sub(usize::from(body.height - page.height));
    for (y, (line, danger)) in (body.y + page.height..).zip(fixed.iter().skip(drop)) {
        frame.buffer_mut().set_stringn(
            body.x,
            y,
            line,
            usize::from(body.width),
            if *danger { emphasis } else { plain },
        );
    }
}

/// Draws the lines of a scrolling page into `body`, starting `ui.overlay_scroll()` lines down
/// (clamped to the last screenful); returns the first and last line drawn (1-based) and the total
/// when the page overflows, for the key line.
fn draw_page(
    frame: &mut Frame<'_>,
    lines: &[String],
    scroll: u16,
    body: Rect,
    style: Style,
) -> Option<(usize, usize, usize)> {
    let height = usize::from(body.height);
    let last = lines.len().saturating_sub(height);
    let skip = usize::from(scroll).min(last);
    for (offset, line) in lines.iter().skip(skip).take(height).enumerate() {
        let y = body.y + u16::try_from(offset).unwrap_or(0);
        frame
            .buffer_mut()
            .set_stringn(body.x, y, line, usize::from(body.width), style);
    }
    (lines.len() > height).then(|| (skip + 1, (skip + height).min(lines.len()), lines.len()))
}

/// The key line's scrolling suffix when a page overflows.
fn page_keys(keys: &str, position: Option<(usize, usize, usize)>) -> String {
    match position {
        Some((first, last, total)) => format!("{keys}  j/k scroll  {first}–{last} of {total}"),
        None => keys.to_owned(),
    }
}

/// Draws the confirmation overlay: `plan`'s own words, word-wrapped and scrollable
/// ([`page_display_lines`]) so a hundred-row question is readable to its last character.
///
/// The body is [`RoleName::TextPrimary`] — the one paragraph in this crate genuinely painted on
/// agentlemancer's own ground rather than the terminal's ambient foreground (`design/README.md`'s
/// `text.primary` role, and `ADR-0014`'s note that the overlays are exactly the surfaces that
/// role is for).
pub(super) fn draw_confirm(
    frame: &mut Frame<'_>,
    ui: &UiState,
    confirmation: &Confirmation,
    area: Rect,
) {
    let theme = ui.design().theme();
    let keys = confirm_keys_for(confirmation.default, ui.words());
    let body_rect = overlay_layout(area).0;
    let lines = wrap_text_lines(
        &dialog_text(&confirmation.reason.full_in(ui.words())),
        body_rect.width.max(1),
    );
    let height = usize::from(body_rect.height);
    let last = lines.len().saturating_sub(height);
    let skip = usize::from(ui.overlay_scroll()).min(last);
    let position =
        (lines.len() > height).then(|| (skip + 1, (skip + height).min(lines.len()), lines.len()));
    let body = overlay_chrome(
        frame.buffer_mut(),
        area,
        "confirm",
        &page_keys(keys, position),
        Some(theme),
    );
    if body.height == 0 {
        return;
    }
    let style = Style::default().fg(theme.color(RoleName::TextPrimary));
    draw_page(frame, &lines, ui.overlay_scroll(), body, style);
}

/// Draws the notices overlay: every notice's summary and full detail, then the last sweep's
/// per-row report, word-wrapped and scrollable ([`page_display_lines`]) — never truncated here,
/// unlike the footer's one-line summary.
///
/// The body is [`RoleName::TextPrimary`], the same reasoning as [`draw_confirm`]'s own doc.
pub(super) fn draw_notices(frame: &mut Frame<'_>, ui: &UiState, notices: &Notices, area: Rect) {
    let body_rect = overlay_layout(area).0;
    let lines = notices_page_lines(notices, ui, body_rect.width.max(1));
    let height = usize::from(body_rect.height);
    let last = lines.len().saturating_sub(height);
    let skip = usize::from(ui.overlay_scroll()).min(last);
    let position =
        (lines.len() > height).then(|| (skip + 1, (skip + height).min(lines.len()), lines.len()));
    let body = overlay_chrome(
        frame.buffer_mut(),
        area,
        "notices",
        &page_keys("esc close", position),
        None,
    );
    if body.height == 0 {
        return;
    }
    let style = Style::default().fg(ui.design().theme().color(RoleName::TextPrimary));
    draw_page(frame, &lines, ui.overlay_scroll(), body, style);
}

/// The info overlay's key line.
const INFO_KEYS: &str = "j/k scroll   esc close";

/// The info overlay's **display lines** at `width` cells: every fact of `subject` — the
/// [`detail_lines`] the detail pane draws, so the two surfaces cannot disagree (R26) —
/// word-wrapped on its own (a word wider than the pane hard-broken), in order; for a worktree,
/// the overlay alone then adds its `GitHub:` lines ([`github_lines`]), and for an agent or a
/// Session its ledger block ([`ledger::ledger_lines`]). The one geometry
/// [`draw_info`] draws and [`info_scroll_limit`] bounds the scroll with, so every display line — a
/// long fact's last characters included — is reachable at some scroll position.
pub(super) fn info_display_lines(
    view: &UiView<'_>,
    ui: &UiState,
    subject: &InfoSubject,
    width: u16,
) -> Vec<String> {
    let mut lines: Vec<String> = detail_lines(view, ui, subject)
        .iter()
        .flat_map(|fact| wrap_words(&dialog_text(fact.text()), width))
        .collect();
    match subject {
        InfoSubject::Chamber(_) => {
            for line in github_lines(view) {
                lines.extend(wrap_words(&line, width));
            }
        }
        // The ledger block (ADR-0049): the overlay alone adds it, for an agent and for a Session
        // whether Raised, Buried or Catalog-only — not in `detail_lines`, which the detail pane
        // and the Finder's pane also draw (no row, pane or table changes in this slice).
        InfoSubject::Card(id) | InfoSubject::Finder(crate::catalog::FinderPick::Session(id)) => {
            for line in ledger::ledger_lines(view, ui, id) {
                lines.extend(wrap_words(&dialog_text(&line), width));
            }
        }
        InfoSubject::Crypt(_) | InfoSubject::Finder(crate::catalog::FinderPick::Crypt(_)) => {}
    }
    lines
}

/// The info overlay's last lines on a worktree: what reaching GitHub last cost, from
/// each host's latest `rateLimit` — github.com's line first and unnamed, each Enterprise host's
/// named (`ADR-0048`) — or that no call was made yet, or that the lane is off, so the network
/// reach and its cost are visible where PR facts are read. None for a shell that holds no GitHub
/// facts at all (no lanes, [`crate::CockpitFacts::EMPTY`]): there is no lane to report.
fn github_lines(view: &UiView<'_>) -> Vec<String> {
    let Some(github) = view.cockpit.github.as_ref() else {
        return Vec::new();
    };
    if !github.pull_requests {
        return vec!["GitHub: off".to_owned()];
    }
    if github.last_calls.is_empty() {
        return vec!["GitHub: no call yet".to_owned()];
    }
    let (github_com, enterprise): (Vec<_>, Vec<_>) = github
        .last_calls
        .values()
        .partition(|rate| rate.host.is_github_com());
    github_com
        .into_iter()
        .chain(enterprise)
        .map(|rate| {
            let host = if rate.host.is_github_com() {
                String::new()
            } else {
                format!(
                    " {}",
                    InertText::from_untrusted(rate.host.as_str()).as_str()
                )
            };
            format!(
                "GitHub{host}: last call {} · cost {} points · {} of {} left",
                age_words(view.now, rate.at),
                rate.cost,
                rate.remaining,
                rate.limit
            )
        })
        .collect()
}

/// Whether the info overlay on `subject`, scrolled to `scroll` in `frame`, shows any display line
/// of its fact number `fact` — the PR planner's half for the overlay (R15): a fact
/// scrolled out of the body is not drawn.
pub(super) fn info_fact_on_screen(
    view: &UiView<'_>,
    ui: &UiState,
    subject: &InfoSubject,
    scroll: u16,
    frame: &FrameLayout,
    fact: usize,
) -> bool {
    let body = overlay_layout(frame.content).0;
    if body.width == 0 || body.height == 0 {
        return false;
    }
    let facts = detail_lines(view, ui, subject);
    let Some(own) = facts.get(fact) else {
        return false;
    };
    let start: usize = facts[..fact]
        .iter()
        .map(|line| wrap_words(&dialog_text(line.text()), body.width).len())
        .sum();
    let end = start + wrap_words(&dialog_text(own.text()), body.width).len();
    let total = info_display_lines(view, ui, subject, body.width).len();
    let skip = usize::from(scroll).min(total.saturating_sub(usize::from(body.height)));
    start < skip + usize::from(body.height) && end > skip
}

/// The largest scroll the info overlay on `subject` takes in `frame` (the frame's one geometry,
/// R22), in display lines: the offset at which its last display line sits on the body's
/// last line (`0` when everything fits). `j`/`k` and the wheel step within `0..=` this, so the
/// scroll never passes the end — a press the screen cannot show would cost a dead press back — and
/// the last screenful is always reachable.
#[must_use]
pub fn info_scroll_limit(
    view: &UiView<'_>,
    ui: &UiState,
    subject: &InfoSubject,
    frame: &FrameLayout,
) -> u16 {
    let body = overlay_layout(frame.content).0;
    if body.width == 0 || body.height == 0 {
        return 0;
    }
    if let Some(card) = cockpit::narrow_info_card(view, ui, frame.content) {
        return cockpit::info_sheet_limit(view, ui, card, body);
    }
    let total = info_display_lines(view, ui, subject, body.width).len();
    u16::try_from(total.saturating_sub(usize::from(body.height))).unwrap_or(u16::MAX)
}

/// Draws the info overlay (`i`): the facts of `subject` as display lines
/// ([`info_display_lines`]), starting `scroll` display lines down — clamped to the last
/// screenful — so a long list, and a single fact longer than the body, stays reachable in a short
/// pane.
pub(super) fn draw_info(
    buf: &mut Buffer,
    view: &UiView<'_>,
    ui: &UiState,
    subject: &InfoSubject,
    scroll: u16,
    area: Rect,
) {
    let title = cockpit::detail_heading(view, ui, subject);
    let body = overlay_chrome(buf, area, &title, INFO_KEYS, None);
    if body.height == 0 || body.width == 0 {
        return;
    }
    if let Some(card) = cockpit::narrow_info_card(view, ui, area) {
        cockpit::draw_info_sheet(buf, view, ui, card, scroll, (area, body));
        return;
    }
    let lines = info_display_lines(view, ui, subject, body.width);
    let last = lines.len().saturating_sub(usize::from(body.height));
    let skip = usize::from(scroll).min(last);
    let style = Style::default().fg(ui.design().theme().color(RoleName::TextPrimary));
    for (offset, line) in lines
        .iter()
        .skip(skip)
        .take(usize::from(body.height))
        .enumerate()
    {
        let y = body.y + u16::try_from(offset).unwrap_or(0);
        buf.set_stringn(body.x, y, line, usize::from(body.width), style);
    }
}

/// The project `crypt` names this tick, if it is drawn.
pub(super) fn find_crypt<'a>(
    view: &UiView<'a>,
    crypt: &CryptId,
) -> Option<&'a agentlemancer_core::domain::Crypt> {
    view.derived.crypts.iter().find(|drawn| drawn.id == *crypt)
}

/// The go-to picker's key line.
const GO_PICKER_KEYS: &str = "j/k move   enter go   esc close";

/// The go-to picker's footer when neither focus source has observed any of the worktree's places
/// (`ADR-0031` "Ranking"): the preselection is the first place in (window, tab, pane) order, and
/// the picker says so rather than letting tab order pass for recency.
pub const GO_PICKER_TAB_ORDER: &str = "tab order — no focus seen yet";

/// The mark a parked place wears: choosing it is Call, never Jump.
const GO_PICKER_PARKED: &str = "shadowrealm (parked)";

/// One line of the go-to picker's body: a window-and-tab group header (no choice), a place, or
/// one of the two create rows.
struct GoPickerLine {
    /// The line's text, every foreign string already minted inert.
    text: String,
    /// The parked mark, reserved at the right of a place line so truncation cannot take it.
    parked: bool,
    /// What `enter` sends with this line highlighted; `None` on a group header.
    choice: Option<GoChoice>,
}

/// The go-to picker's lines for one worktree: its places grouped `window N · tab M
/// <tab title>`, each `pane <id>  in <cwd suffix>  <agent glyph and title>`, then `＋ new tab
/// here` and `＋ in the Portal` — the same order [`crate::view::go_choices`] steps through.
fn go_picker_lines(view: &UiView<'_>, ui: &UiState, found: &Chamber) -> Vec<GoPickerLine> {
    let mut lines = place_lines(view, ui, found, found.places.iter());
    lines.push(GoPickerLine {
        text: "＋ new tab here".to_owned(),
        parked: false,
        choice: Some(GoChoice::NewTab),
    });
    lines.push(GoPickerLine {
        text: "＋ in the Portal".to_owned(),
        parked: false,
        choice: Some(GoChoice::InPortal),
    });
    lines
}

/// The place picker's lines (`ADR-0044`): [`place_lines`] over the places that are not parked, no
/// create rows — `t` in the Summon picker is the new tab.
fn landing_picker_lines(view: &UiView<'_>, ui: &UiState, found: &Chamber) -> Vec<GoPickerLine> {
    place_lines(
        view,
        ui,
        found,
        crate::view::landing_places(found).into_iter(),
    )
}

/// Window-and-tab group headers (only above a place that is kept) and one line per place.
fn place_lines<'a>(
    view: &UiView<'_>,
    ui: &UiState,
    found: &Chamber,
    places: impl Iterator<Item = &'a agentlemancer_core::domain::Place>,
) -> Vec<GoPickerLine> {
    let glyphs = ui.design().glyphs();
    let mut lines = Vec::new();
    let mut group = None;
    for place in places {
        if group != Some((place.window, place.tab)) {
            group = Some((place.window, place.tab));
            let mut header = format!(
                "window {} · tab {}",
                place.window.as_u64(),
                place.tab.as_u64()
            );
            if let Some(title) = place.tab_title.as_ref().map(InertText::as_str)
                && !title.is_empty()
            {
                header.push_str("  ");
                header.push_str(title);
            }
            lines.push(GoPickerLine {
                text: header,
                parked: false,
                choice: None,
            });
        }
        let pane = place.pane.pane();
        let mut text = format!(
            "pane {}  in {}",
            pane.as_u64(),
            cwd_suffix(found, &place.cwd)
        );
        if let Some(card) = place
            .card
            .as_ref()
            .and_then(|card| view.derived.cards.iter().find(|found| found.id == *card))
        {
            text.push_str("  ");
            text.push_str(glyphs.state(card.state));
            text.push(' ');
            // The agent's title is the Harness's bytes: minted inert here, at the interpolation
            // (`ADR-0026`). An empty one falls back to the folder, which `display_title` already
            // mints — encoding that again would spell the placeholders themselves.
            if card.title.is_empty() {
                text.push_str(&display_title(&card.title, &card.folder));
            } else {
                text.push_str(&inert(&card.title));
            }
        }
        lines.push(GoPickerLine {
            text,
            parked: place.parked,
            choice: Some(GoChoice::Place(pane)),
        });
    }
    lines
}

/// Where a place's cwd sits inside its worktree: `.` for the worktree's own folder, `./<rest>`
/// below it, minted inert (`ADR-0026`). A cwd outside the folder (which `reconcile`'s
/// longest-prefix match rules out) is shown whole rather than cut to a misleading suffix.
fn cwd_suffix(found: &Chamber, cwd: &Path) -> String {
    match cwd.strip_prefix(found.id.as_path()) {
        Ok(rest) if rest.as_os_str().is_empty() => ".".to_owned(),
        Ok(rest) => inert(&format!("./{}", rest.to_string_lossy())),
        Err(_) => inert(&cwd.to_string_lossy()),
    }
}

/// Which of the two place pickers is drawn: the go-to picker (places and two create rows) or the
/// Summon's place picker (places that are not parked, nothing else).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum PickerKind {
    /// The go-to picker.
    Go,
    /// The place picker (`ADR-0044`).
    Landing,
}

/// Draws a place picker: its lines with the highlighted choice marked, scrolled so it
/// stays in view, and — when neither focus source has seen any place — the
/// [`GO_PICKER_TAB_ORDER`] footer on the body's last row. A worktree this frame no longer draws
/// says so in one line; `enter` still sends the choice, and `plan` refuses it honestly.
pub(super) fn draw_picker(
    buf: &mut Buffer,
    view: &UiView<'_>,
    ui: &UiState,
    chamber: &ChamberId,
    selected: GoChoice,
    (area, kind): (Rect, PickerKind),
) {
    let located = find_chamber(view.derived, chamber);
    let found = located.map(|(_, found)| found);
    let title = match kind {
        PickerKind::Go => located.map_or_else(
            || "go to worktree".to_owned(),
            |(crypt, found)| format!("go to {}", chamber_label(crypt, found)),
        ),
        PickerKind::Landing => format!(
            "{} {}",
            Phrase::LandingPickerTitle.display(ui.words()),
            located.map_or_else(
                || "worktree".to_owned(),
                |(crypt, found)| chamber_label(crypt, found)
            )
        ),
    };
    let keys = match kind {
        PickerKind::Go => GO_PICKER_KEYS,
        PickerKind::Landing => Phrase::LandingPickerKeys.display(ui.words()),
    };
    let body = overlay_chrome(buf, area, &title, keys, None);
    if body.height == 0 {
        return;
    }
    let Some(found) = found else {
        buf.set_string(
            body.x,
            body.y,
            truncate(
                &format!(
                    "{} is not drawn this tick",
                    inert(&chamber.as_path().to_string_lossy())
                ),
                body.width,
            ),
            Style::default(),
        );
        return;
    };
    let theme = ui.design().theme();
    let dim = Style::default().fg(theme.color(RoleName::TextDim));
    let tab_order = ranked_place(found, ui).is_none();
    let (list_height, footer_row) = if tab_order && body.height >= 2 {
        (body.height - 1, Some(body.y + body.height - 1))
    } else {
        (body.height, None)
    };
    let lines = match kind {
        PickerKind::Go => go_picker_lines(view, ui, found),
        PickerKind::Landing => landing_picker_lines(view, ui, found),
    };
    let highlighted = lines
        .iter()
        .position(|line| line.choice == Some(selected))
        .unwrap_or(0);
    let start = (highlighted + 1).saturating_sub(usize::from(list_height));
    let selected_style = if ui.focus() == PaneFocus::Focused {
        Style::default()
            .fg(theme.color(RoleName::TextSelected))
            .add_modifier(Modifier::BOLD)
    } else {
        Style::default()
    };
    for (y, line) in (body.y..body.y + list_height).zip(lines.iter().skip(start)) {
        let Some(choice) = line.choice else {
            buf.set_string(body.x, y, truncate(&line.text, body.width), dim);
            continue;
        };
        let is_selected = choice == selected;
        let prefix = if is_selected {
            SELECTION_MARKER
        } else {
            SELECTION_BLANK
        };
        let style = if is_selected {
            selected_style
        } else {
            Style::default()
        };
        let text = format!("{prefix}{}", line.text);
        if !line.parked {
            buf.set_string(body.x, y, truncate(&text, body.width), style);
            continue;
        }
        // The parked mark is reserved first, so a long title gives way before it does: choosing a
        // parked place is Call, and a line that hid that would mislead.
        let mark_width = cell_width(GO_PICKER_PARKED) + 2;
        let head_room = body.width.saturating_sub(mark_width);
        let head = truncate(&text, head_room);
        let head_width = cell_width(&head);
        buf.set_string(body.x, y, &head, style);
        let mark = truncate(
            &format!("  {GO_PICKER_PARKED}"),
            body.width.saturating_sub(head_width),
        );
        buf.set_string(body.x + head_width, y, mark, dim);
    }
    if let Some(row) = footer_row {
        buf.set_string(body.x, row, truncate(GO_PICKER_TAB_ORDER, body.width), dim);
    }
}

/// Every fact the info overlay shows for one worktree, one per line (`ADR-0032`'s
/// table): the path, the project, the branch, the listing's provenance, the listed `HEAD`,
/// `locked` and `prunable`, the folder's presence, the creation time, the location, the
/// configured upstream (and whether git reports it gone), the merge state, the changed /
/// untracked / conflicted counts, the lines, the last commit (Arc 17, Q8 (a)), and the
/// project's base.
///
/// Each line is `label: value`, where the value is the fact with its age ("· 4s ago", measured to
/// [`UiView::now`]), or `Unknown — <reason>`, or `not looked at yet`, or the not-applicable
/// reason in words (`no git facts: plain folder`, `main checkout: no creation time`, `bare
/// repository: no working tree`, `this is the base`). Never a value the answer does not hold.
/// The separator, the dash and the lines' minus are `glyphs`' tier's (` - `, ` - `, `-` in
/// ascii), so an ascii overlay stays 7-bit.
///
/// **Ages** (step0-r6 F-4, r7 F-2): the listing facts (`HEAD`, `locked`, `prunable`) are aged
/// from the listing's own sample instant, which a cached or stale listing keeps unchanged; the
/// folder's presence and the creation time from their **own** learned instants, because they are
/// read separately each gather; every other fact from its own learned instant. Remote facts add
/// "as of the last fetch". Every foreign string — a path, a branch, a remote, git's stderr — is
/// minted inert at its interpolation (`ADR-0026`).
///
/// One line saying so when the worktree is not drawn this tick (hidden, removed): nothing about it
/// is shown from a remembered tick.
#[must_use]
pub fn info_lines(view: &UiView<'_>, glyphs: Glyphs, chamber: &ChamberId) -> Vec<String> {
    let Some((crypt, found)) = find_chamber(view.derived, chamber) else {
        return vec![format!(
            "{} is not drawn this tick{}esc closes",
            inert(&chamber.as_path().to_string_lossy()),
            glyphs.dash()
        )];
    };
    let now = view.now;
    let listing_sample = match &found.listing {
        ListingProvenance::Fresh { sampled } => Some(*sampled),
        ListingProvenance::Stale { last_sampled, .. } => Some(*last_sampled),
        ListingProvenance::Resolved | ListingProvenance::PlainFolder => None,
    };
    let listed = |answer: &GitAnswer<bool>| {
        spell(glyphs, answer, now, listing_sample, |value| {
            yes_no(*value).to_owned()
        })
    };
    let mut lines = vec![
        format!("path: {}", inert(&found.id.as_path().to_string_lossy())),
        format!("project: {}", inert(&crypt.title)),
        format!(
            "branch: {}",
            found.branch.as_ref().map_or_else(
                || "none named by a listing".to_owned(),
                |branch| inert(branch.as_str())
            )
        ),
        format!("listing: {}", listing_words(glyphs, &found.listing, now)),
        format!(
            "HEAD: {}",
            spell(glyphs, &found.head, now, listing_sample, |head| head
                .as_ref()
                .map_or_else(
                    || "none (bare)".to_owned(),
                    |oid| short_oid(oid.as_str())
                ))
        ),
        format!("locked: {}", listed(&found.locked)),
        format!("prunable: {}", listed(&found.prunable)),
        format!(
            "folder: {}",
            spell(
                glyphs,
                &found.folder,
                now,
                None,
                |presence| match presence {
                    FolderPresence::Present => "present".to_owned(),
                    FolderPresence::Gone => "gone".to_owned(),
                }
            )
        ),
        format!(
            "created: {}",
            spell(glyphs, &found.created, now, None, |created| created
                .utc_minute())
        ),
        format!(
            "location: {}",
            spell(glyphs, &found.location, now, None, |location| {
                location_words(glyphs, location, now)
            })
        ),
        format!(
            "upstream: {}",
            spell(glyphs, &found.upstream, now, None, |upstream| {
                upstream_words(upstream.as_ref())
            })
        ),
    ];
    lines.extend(fact_lane_lines(glyphs, found, now));
    lines.push(format!("base: {}", base_words(glyphs, &crypt.kind, now)));
    lines
}

/// [`info_lines`]' fact-lane lines (`ADR-0032`): the merge state, the changed / untracked /
/// conflicted counts, the lines and the last commit, each aged from its own learned instant.
fn fact_lane_lines(glyphs: Glyphs, found: &Chamber, now: Option<ElapsedMillis>) -> [String; 6] {
    let facts = &found.facts;
    [
        format!(
            "merged: {}",
            spell(glyphs, &facts.merge, now, None, merge_words)
        ),
        format!(
            "changed: {}",
            spell(glyphs, &facts.changed, now, None, u32::to_string)
        ),
        format!(
            "untracked: {}",
            spell(glyphs, &facts.untracked, now, None, u32::to_string)
        ),
        format!(
            "conflicted: {}",
            spell(glyphs, &facts.conflicted, now, None, u32::to_string)
        ),
        format!(
            "lines: {}",
            spell(glyphs, &facts.lines, now, None, |(added, removed)| format!(
                "+{added} {}{removed}",
                glyphs.mark(Mark::Minus)
            ))
        ),
        format!(
            "last commit: {}",
            spell(glyphs, &facts.last_commit, now, None, |commit| {
                commit_words(glyphs, commit)
            })
        ),
    ]
}

/// A configured upstream in words: `origin/feature`, `origin/feature: gone` when git reports it
/// so, or `none configured`.
fn upstream_words(upstream: Option<&agentlemancer_core::git_facts::Upstream>) -> String {
    upstream.map_or_else(
        || "none configured".to_owned(),
        |upstream| {
            let name = inert(upstream_name(&upstream.name));
            if upstream.gone {
                format!("{name}: gone")
            } else {
                name
            }
        },
    )
}

/// Where the worktree's work stands against the base, in words.
fn merge_words(merge: &MergeState) -> String {
    match merge {
        MergeState::Merged => "merged".to_owned(),
        MergeState::Empty => "empty: no work of its own".to_owned(),
        MergeState::Landed { files } => format!("merged (squash: {files} files landed)"),
        MergeState::PartlyLanded { landed, of } => format!("partly landed: {landed} of {of} files"),
        MergeState::Unmerged => "not merged".to_owned(),
    }
}

/// The last commit: its short id, its subject minted inert, and its committer date.
fn commit_words(glyphs: Glyphs, commit: &agentlemancer_core::git_facts::CommitSummary) -> String {
    format!(
        "{} {}{}{}",
        short_oid(commit.oid.as_str()),
        inert(&commit.subject),
        glyphs.separator(),
        commit.at.utc_minute()
    )
}

/// The info overlay's lines for one project header (`i` on it): its title, its
/// folder, its worktree listing and its base — the place a project whose listing never
/// succeeded, with no worktree row to press `i` on, says why (`ADR-0031`: "the project header
/// says so (Unknown, never 'no worktrees')").
///
/// The listing reads `fresh · listed <age>`, `stale · last listed <age> · refresh Unknown —
/// <reason>`, `Unknown — no listing has succeeded yet: <reason>`, `not looked at yet`, or — for a
/// project that is not a repository — `no git facts: plain folder`. Every foreign string is
/// minted inert at its interpolation (`ADR-0026`). One line saying so when the project is not
/// drawn this tick. The separator and the dash are `glyphs`' tier's.
#[must_use]
pub fn project_info_lines(view: &UiView<'_>, glyphs: Glyphs, crypt: &CryptId) -> Vec<String> {
    let (sep, dash) = (glyphs.separator(), glyphs.dash());
    let Some(found) = find_crypt(view, crypt) else {
        return vec![format!(
            "{} is not drawn this tick{dash}esc closes",
            inert(&crypt.as_path().to_string_lossy())
        )];
    };
    let now = view.now;
    let listing = match &found.kind {
        CryptKind::Repository { listing, .. } => match listing {
            ListingState::Fresh { sampled } => {
                format!("fresh{sep}listed {}", age_words(now, *sampled))
            }
            ListingState::Stale {
                last_sampled,
                failed,
            } => format!(
                "stale{sep}last listed {}{sep}refresh Unknown{dash}{}",
                age_words(now, *last_sampled),
                inert(&failed.found)
            ),
            ListingState::Never { failed } => format!(
                "Unknown{dash}no listing has succeeded yet: {}",
                inert(&failed.found)
            ),
            ListingState::NotAsked => "not looked at yet".to_owned(),
        },
        CryptKind::Folder | CryptKind::Home | CryptKind::NoFolder => {
            inapplicable_words(Inapplicable::PlainFolder).to_owned()
        }
    };
    vec![
        format!("project: {}", crypt_title(found)),
        format!("path: {}", inert(&found.id.as_path().to_string_lossy())),
        format!("listing: {listing}"),
        format!("base: {}", base_words(glyphs, &found.kind, now)),
    ]
}

/// The project's base branch in words (with which rule chose it), or why there is none.
fn base_words(glyphs: Glyphs, kind: &CryptKind, now: Option<ElapsedMillis>) -> String {
    match kind {
        CryptKind::Repository { base, .. } => spell(glyphs, base, now, None, base_name),
        CryptKind::Folder | CryptKind::Home | CryptKind::NoFolder => {
            inapplicable_words(Inapplicable::PlainFolder).to_owned()
        }
    }
}

/// A known base branch's name and the rule that chose it, `main (origin/HEAD)`; the name minted
/// inert.
pub(super) fn base_name(base: &agentlemancer_core::git_facts::BaseBranch) -> String {
    let source = match base.source {
        agentlemancer_core::git_facts::BaseSource::OriginHeadLocal => "origin/HEAD",
        agentlemancer_core::git_facts::BaseSource::OriginHeadRemote => {
            "origin/HEAD, remote-tracking"
        }
        agentlemancer_core::git_facts::BaseSource::Main => "no origin/HEAD: main",
        agentlemancer_core::git_facts::BaseSource::Master => "no origin/HEAD: master",
    };
    format!("{} ({source})", inert(base.name.as_str()))
}

/// A configured upstream as the user names it: `origin/feature` for git's
/// `refs/remotes/origin/feature`, any other ref whole. Foreign text, not yet inert.
pub(super) fn upstream_name(name: &agentlemancer_core::git_facts::RefName) -> &str {
    let full = name.as_str();
    full.strip_prefix("refs/remotes/").unwrap_or(full)
}

/// `yes`/`no` for a listing flag.
pub(super) const fn yes_no(value: bool) -> &'static str {
    if value { "yes" } else { "no" }
}

/// A commit id's first twelve hex digits — enough to find it, short enough for the pane.
pub(super) fn short_oid(oid: &str) -> String {
    oid.chars().take(12).collect()
}

/// One answer, spelled for the overlay: the value with its age (from `aged_from` when given — the
/// listing's sample instant — else the answer's own learned instant), `Unknown — <reason>`, `not
/// looked at yet`, or the not-applicable reason in words; the separator and the dash `glyphs`'.
fn spell<T>(
    glyphs: Glyphs,
    answer: &GitAnswer<T>,
    now: Option<ElapsedMillis>,
    aged_from: Option<ElapsedMillis>,
    value: impl Fn(&T) -> String,
) -> String {
    match answer {
        GitAnswer::Known {
            value: known,
            learned,
        } => format!(
            "{}{}{}",
            value(known),
            glyphs.separator(),
            age_words(now, aged_from.unwrap_or(*learned))
        ),
        GitAnswer::Unknown(failure) => {
            format!("Unknown{}{}", glyphs.dash(), inert(&failure.found))
        }
        GitAnswer::NotAsked => "not looked at yet".to_owned(),
        GitAnswer::NotApplicable(reason) => inapplicable_words(*reason).to_owned(),
    }
}

/// How long ago `learned` was, to this frame's clock: `4s ago`, or `age ?` without a clock.
pub(super) fn age_words(now: Option<ElapsedMillis>, learned: ElapsedMillis) -> String {
    let millis =
        now.and_then(|now| i64::try_from(now.as_u64().saturating_sub(learned.as_u64())).ok());
    match millis {
        Some(_) => format!("{} ago", age_tag(millis)),
        None => format!("age {}", age_tag(None)),
    }
}

/// Why a fact does not exist for a row, in words (step0-r6 F-3).
pub(super) const fn inapplicable_words(reason: Inapplicable) -> &'static str {
    match reason {
        Inapplicable::PlainFolder => "no git facts: plain folder",
        Inapplicable::MainCheckout => "main checkout: no creation time",
        Inapplicable::BareRepository => "bare repository: no working tree",
        Inapplicable::IsTheBase => "this is the base",
        Inapplicable::Unborn => "no commit yet",
    }
}

/// Where the row came from, in words: a fresh or stale listing with its sample's age (a stale
/// one with the refresh's failure), a Card-proven row no listing names, or a plain folder.
fn listing_words(
    glyphs: Glyphs,
    listing: &ListingProvenance,
    now: Option<ElapsedMillis>,
) -> String {
    let (sep, dash) = (glyphs.separator(), glyphs.dash());
    match listing {
        ListingProvenance::Fresh { sampled } => {
            format!("fresh{sep}listed {}", age_words(now, *sampled))
        }
        ListingProvenance::Stale {
            last_sampled,
            failed,
        } => format!(
            "stale{sep}last listed {}{sep}refresh Unknown{dash}{}",
            age_words(now, *last_sampled),
            inert(&failed.found)
        ),
        ListingProvenance::Resolved => {
            "Card-proven: a Session's folder resolved here; no listing names it".to_owned()
        }
        ListingProvenance::PlainFolder => inapplicable_words(Inapplicable::PlainFolder).to_owned(),
    }
}

/// A worktree's location in words: local-only (with what it tracks), pushed to each remote with
/// ahead/behind "as of the last fetch", or detached. Each remote's counts carry **their own**
/// age (`counted <age>`): they are answered in the fact lane at their own instant, apart from
/// the refs sample the enclosing location is aged from.
fn location_words(glyphs: Glyphs, location: &Location, now: Option<ElapsedMillis>) -> String {
    match location {
        Location::LocalOnly { tracks: None } => "local only".to_owned(),
        Location::LocalOnly {
            tracks: Some(upstream),
        } => format!("local only, tracks {}", inert(upstream.as_str())),
        Location::Detached => "detached HEAD".to_owned(),
        Location::Pushed(remotes) => {
            let each: Vec<String> = remotes
                .iter()
                .map(|remote| {
                    let counts = match &remote.ahead_behind {
                        GitAnswer::Known {
                            value: (ahead, behind),
                            learned,
                        } => format!(
                            "ahead {ahead}, behind {behind}{}counted {}",
                            glyphs.separator(),
                            age_words(now, *learned)
                        ),
                        GitAnswer::Unknown(failure) => format!(
                            "ahead/behind Unknown{}{}",
                            glyphs.dash(),
                            inert(&failure.found)
                        ),
                        GitAnswer::NotAsked => "ahead/behind not looked at yet".to_owned(),
                        GitAnswer::NotApplicable(reason) => inapplicable_words(*reason).to_owned(),
                    };
                    format!("{} {counts}", inert(remote.remote.as_str()))
                })
                .collect();
            format!("pushed to {}, as of the last fetch", each.join("; "))
        }
    }
}

/// The gap, in cells, between the help's key column and its descriptions.
const HELP_KEY_GAP: u16 = 2;
/// The gap, in cells, between two columns of help entries.
const HELP_COLUMN_GAP: u16 = 3;
/// The narrowest description column [`draw_help`] shares a line with the keys for; narrower, every
/// key takes its own line and its description the lines under it.
const HELP_MIN_EFFECT: u16 = 8;

/// The key column's width in a help column `width` cells wide: among the key widths that hold at
/// least three quarters of the keys and are at most two fifths of the column, the one whose table
/// is shortest, the wider on a tie. A key wider than the column takes a line of its own rather
/// than pushing every description right (`right-click / ctrl+click` at 40); the floor keeps that a
/// rare long key's cost, never most of them.
fn help_key_column(entries: &[HelpItem], width: u16) -> u16 {
    let limit = width.saturating_mul(2) / 5;
    let mut widths: Vec<u16> = entries
        .iter()
        .map(|entry| cell_width(&entry.keys))
        .collect();
    widths.sort_unstable();
    let floor = (widths.len() * 3)
        .div_ceil(4)
        .checked_sub(1)
        .and_then(|index| widths.get(index).copied())
        .unwrap_or(0);
    widths.dedup();
    let tall = |key_column: u16| -> usize {
        entries
            .iter()
            .map(|entry| help_entry_lines(entry, key_column, width).len())
            .sum()
    };
    widths
        .iter()
        .copied()
        .filter(|cells| (floor..=limit).contains(cells))
        .min_by_key(|key_column| (tall(*key_column), std::cmp::Reverse(*key_column)))
        .or_else(|| widths.iter().copied().filter(|cells| *cells <= limit).max())
        .unwrap_or(0)
}

/// Where the descriptions start in a help column `width` cells wide, `key_column` wide keys.
const fn help_effect_at(key_column: u16, width: u16) -> u16 {
    if width >= key_column + HELP_KEY_GAP + HELP_MIN_EFFECT {
        key_column + HELP_KEY_GAP
    } else {
        HELP_KEY_GAP
    }
}

/// One entry of the key map as the layout reads it: [`crate::input::HelpEntry`] with its words already
/// in the tier's prose and its Glyph slot already written.
struct HelpItem {
    keys: String,
    /// A Spell's two-cell Glyph slot, drawn at the effect column before the text.
    slot: Option<String>,
    text: String,
    section: Option<&'static str>,
}

/// One drawn line of a [`HelpItem`]: the key (first line only), the slot (first line only) and its
/// piece of the text, `indent` cells in from the effect column.
struct HelpLine {
    key: String,
    slot: Option<String>,
    text: String,
    indent: u16,
}

/// Cells a slot and the space after it take before a Spell entry's name.
const HELP_SLOT_INDENT: u16 = 3;

/// The map `?` draws — `key_map` over the visible catalog — as layout items. Paint and scroll both
/// read exactly this, so the scroll limit reaches the last Spell entry and no digit is listed that
/// the catalog does not bind.
fn help_items(ui: &UiState) -> Vec<HelpItem> {
    let glyphs = ui.design().glyphs();
    let mut first_spell = true;
    crate::input::key_map(ui.words(), ui.spell_catalog())
        .into_iter()
        .map(|entry| match entry {
            crate::input::HelpEntry::Key(help) => HelpItem {
                keys: help.keys.to_owned(),
                slot: None,
                text: help.effect.to_owned(),
                section: help.section,
            },
            crate::input::HelpEntry::Spell(spell) => {
                let text = match &spell.note {
                    Some(note) => format!("{} — {note}", spell.name),
                    None => spell.name.clone(),
                };
                let section = first_spell.then_some(crate::input::NUMBER_KEYS_HEADING);
                first_spell = false;
                HelpItem {
                    keys: spell.key.digit().to_string(),
                    slot: Some(glyphs.spell_slot(spell.mark.as_ref())),
                    text: glyphs.tier_prose(&text).into_owned(),
                    section,
                }
            }
            crate::input::HelpEntry::Unreadable(text) => {
                let section = first_spell.then_some(crate::input::NUMBER_KEYS_HEADING);
                first_spell = false;
                HelpItem {
                    keys: String::new(),
                    slot: None,
                    text: glyphs.tier_prose(&text).into_owned(),
                    section,
                }
            }
        })
        .collect()
}

/// The lines one entry takes in a help column `width` cells wide, each as its key
/// (on the entry's first line only) and its piece of the description, word-wrapped under the
/// description column — never truncated. A Spell's text is aligned under its name, after the slot.
fn help_entry_lines(entry: &HelpItem, key_column: u16, width: u16) -> Vec<HelpLine> {
    let effect_at = help_effect_at(key_column, width);
    let indent = if entry.slot.is_some() {
        HELP_SLOT_INDENT
    } else {
        0
    };
    let wrapped = wrap_words(&entry.text, width.saturating_sub(effect_at + indent));
    let line = |key: String, slot: Option<String>, text: String| HelpLine {
        key,
        slot,
        text,
        indent,
    };
    if cell_width(&entry.keys) + HELP_KEY_GAP <= effect_at {
        wrapped
            .into_iter()
            .enumerate()
            .map(|(index, text)| {
                if index == 0 {
                    line(entry.keys.clone(), entry.slot.clone(), text)
                } else {
                    line(String::new(), None, text)
                }
            })
            .collect()
    } else {
        let mut lines = vec![line(entry.keys.clone(), None, String::new())];
        for (index, text) in wrapped.into_iter().enumerate() {
            lines.push(line(
                String::new(),
                if index == 0 { entry.slot.clone() } else { None },
                text,
            ));
        }
        lines
    }
}

/// One help entry as [`help_flow`] placed it: its index, its column, its first line, and — when
/// it opens a section ([`crate::input::KeyHelp::section`]) — the line its heading takes, directly above it.
struct HelpPlaced {
    entry: usize,
    column: u16,
    row: u16,
    heading: Option<(&'static str, u16)>,
}

/// Flows `lines` (each entry's lines, from [`help_entry_lines`]) top to bottom into `columns`
/// columns `height` lines tall, an entry never split across two. A section's first entry
/// ([`crate::input::KeyHelp::section`]) brings its heading line with it — never split from it — set off by a
/// blank line except at a column's top. With `reserve`, the last column keeps its last line free
/// for the `… n more` count. Returns what was placed, in order — a prefix.
fn help_flow(
    entries: &[HelpItem],
    lines: &[Vec<HelpLine>],
    columns: u16,
    height: u16,
    reserve: bool,
) -> Vec<HelpPlaced> {
    let mut placed = Vec::new();
    let mut column: u16 = 0;
    let mut row: u16 = 0;
    for (index, (entry, entry_lines)) in entries.iter().zip(lines).enumerate() {
        let tall = u16::try_from(entry_lines.len()).unwrap_or(u16::MAX);
        loop {
            let room = if reserve && column + 1 == columns {
                height.saturating_sub(1)
            } else {
                height
            };
            let gap = u16::from(entry.section.is_some() && row > 0);
            let head = u16::from(entry.section.is_some());
            if row.saturating_add(gap + head).saturating_add(tall) <= room {
                placed.push(HelpPlaced {
                    entry: index,
                    column,
                    row: row + gap + head,
                    heading: entry.section.map(|heading| (heading, row + gap)),
                });
                row += gap + head + tall;
                break;
            }
            if row == 0 || column + 1 >= columns {
                return placed;
            }
            column += 1;
            row = 0;
        }
    }
    placed
}

/// The key map's geometry in a help body: how many columns, how wide, the key column, each
/// entry's lines, and — when even the most columns cannot hold every entry — how far it scrolls.
struct HelpLayout {
    columns: u16,
    width: u16,
    height: u16,
    key_column: u16,
    lines: Vec<Vec<HelpLine>>,
    /// Whether the map overflows the body, so it scrolls (`overlay_scroll`, in whole entries).
    scrolls: bool,
    /// The largest scroll, in entries: the fewest entries skipped that leaves the rest fitting
    /// whole, so the last page is full. `0` when nothing overflows.
    limit: usize,
}

/// Lays `entries` out in `body`: the fewest columns, each at least [`DESIGN_WIDTH`] wide, that
/// show every entry, else as many as fit — and then the map scrolls by whole entries.
fn help_layout(entries: &[HelpItem], body: Rect) -> HelpLayout {
    // Widened: a terminal may report a width up to `u16::MAX`, and the gap added before the
    // division would overflow it. The quotient is at most `body.width`, so it fits back.
    let most = ((u32::from(body.width) + u32::from(HELP_COLUMN_GAP))
        / u32::from(DESIGN_WIDTH + HELP_COLUMN_GAP))
    .max(1);
    let most = u16::try_from(most).unwrap_or(1);
    let layout_for = |columns: u16| {
        let width = body.width.saturating_sub(HELP_COLUMN_GAP * (columns - 1)) / columns;
        let key_column = help_key_column(entries, width);
        let lines: Vec<Vec<HelpLine>> = entries
            .iter()
            .map(|entry| help_entry_lines(entry, key_column, width))
            .collect();
        HelpLayout {
            columns,
            width,
            height: body.height,
            key_column,
            lines,
            scrolls: false,
            limit: 0,
        }
    };
    for columns in 1..=most {
        let layout = layout_for(columns);
        if help_flow(entries, &layout.lines, columns, body.height, false).len() == entries.len() {
            return layout;
        }
    }
    let mut layout = layout_for(most);
    layout.scrolls = true;
    layout.limit = (1..entries.len())
        .find(|skip| {
            help_flow(
                &entries[*skip..],
                &layout.lines[*skip..],
                most,
                body.height,
                false,
            )
            .len()
                == entries.len() - skip
        })
        .unwrap_or(entries.len().saturating_sub(1));
    layout
}

/// The largest scroll the key map overlay (`?`) takes in `frame`, in whole entries (`0` when
/// every entry fits): the scroll at which the last entry is on the last page and the page is full.
fn help_scroll_limit(ui: &UiState, frame: &FrameLayout) -> u16 {
    let body = overlay_layout(frame.content).0;
    if body.width == 0 || body.height == 0 {
        return 0;
    }
    u16::try_from(help_layout(&help_items(ui), body).limit).unwrap_or(u16::MAX)
}

/// Draws the key map overlay (`?`): one table of [`crate::input::KEY_HELP`] — each key in a
/// column of its own, styled like a selected Card's title so it reads as the thing to press, its
/// description beside it in the terminal's own default colour, word-wrapped under itself when it
/// is longer than the line (never truncated), in the sections [`crate::input::KeyHelp::section`] names, each
/// under its heading in the list's section-header style. A key wider than two fifths of the
/// column takes a line of its own, its description the lines under it, so one long key never
/// squeezes every description.
///
/// A wide overlay (the cockpit, the full-screen Finder) flows the table into as few columns, each
/// at least [`DESIGN_WIDTH`] wide, as show every entry. Hand check 2026-10-16: the two-lines-per-
/// entry layout this replaces read as a page of line breaks, and at 160 columns still hid 13 keys.
///
/// Renders nothing of its own: the strings are `crate::input::KEY_HELP`'s, which is also what
/// [`crate::input::handle_key`]'s doc table is written from, so the on-screen help and the
/// documented map are one source (`Overlay::Help`). Entries that do not fit are never silently
/// dropped: when even the most columns cannot hold all of [`crate::input::KEY_HELP`], the map
/// scrolls by whole entries exactly as the notices page does (`j`/`k`, the wheel, the key line's
/// `j/k scroll  first–last of total`, counted in entries), and the last column's last line is the
/// same `… n more` affordance [`draw_list`](super::draw_list) uses for a Card list too
/// long for its viewport — an honest count of what is hidden, rather than a `?` that quietly
/// promises fewer keys than agentlemancer actually binds.
pub(super) fn draw_help(buf: &mut Buffer, ui: &UiState, area: Rect) {
    let entries = help_items(ui);
    let layout = help_layout(&entries, overlay_layout(area).0);
    let skip = usize::from(ui.overlay_scroll()).min(layout.limit);
    let suffix = (&entries[skip..], &layout.lines[skip..]);
    let mut placed = help_flow(suffix.0, suffix.1, layout.columns, layout.height, false);
    let overflow = placed.len() < suffix.0.len();
    if overflow {
        placed = help_flow(suffix.0, suffix.1, layout.columns, layout.height, true);
    }
    let position = layout
        .scrolls
        .then(|| (skip + 1, skip + placed.len(), entries.len()));
    let body = overlay_chrome(buf, area, "keys", &page_keys("esc close", position), None);
    if body.height == 0 || body.width == 0 {
        return;
    }
    let (width, key_column, lines) = (layout.width, layout.key_column, suffix.1);
    let most = layout.columns;

    let effect_at = help_effect_at(key_column, width);
    let theme = ui.design().theme();
    let key_style = Style::default().fg(theme.color(RoleName::TextSelected));
    // The list's own section-header style (`draw_section_header`, `Section::Working`).
    let heading_style = Style::default()
        .fg(theme.color(RoleName::TextDim))
        .add_modifier(Modifier::BOLD);
    for spot in &placed {
        let x = body.x + spot.column * (width + HELP_COLUMN_GAP);
        if let Some((heading, row)) = spot.heading {
            buf.set_string(x, body.y + row, truncate(heading, width), heading_style);
        }
        for (offset, line) in lines[spot.entry].iter().enumerate() {
            let y = body.y + spot.row + u16::try_from(offset).unwrap_or(0);
            if !line.key.is_empty() {
                buf.set_string(x, y, truncate(&line.key, width), key_style);
            }
            let mut at = effect_at;
            if let Some(slot) = &line.slot {
                // The slot is written whole at the effect column, two cells, never measured.
                buf.set_string(x + at, y, slot, Style::default());
            }
            at += line.indent;
            if !line.text.is_empty() {
                buf.set_string(
                    x + at,
                    y,
                    truncate(&line.text, width.saturating_sub(at)),
                    Style::default(),
                );
            }
        }
    }

    if overflow {
        let hidden = suffix.0.len() - placed.len();
        let x = body.x + (most - 1) * (width + HELP_COLUMN_GAP);
        buf.set_string(
            x,
            body.y + body.height - 1,
            truncate(&more_indicator(hidden), width),
            Style::default(),
        );
    }
}

#[cfg(test)]
mod force_dialog_tests {
    use std::path::PathBuf;

    use agentlemancer_core::domain::WorktreeTarget;
    use agentlemancer_core::worktree_remove::{
        Answered, BranchChoice, ForceOffer, LockReading, LossSet, ShownDialog, offer_force,
    };
    use ratatui::layout::Rect;

    use super::{force_fixed_lines, force_name_lines, force_page_height, force_page_lines};
    use crate::state::UiState;

    fn offer(basename: &str) -> ForceOffer {
        let target = WorktreeTarget::for_test(
            PathBuf::from("/w/repo"),
            PathBuf::from(format!("/w/{basename}")),
        )
        .unwrap_or_else(|| panic!("a linked worktree"));
        let answered = Answered::for_test(
            BranchChoice::NoBranch,
            ShownDialog {
                branch: None,
                open_panes: (0, Vec::new()),
                buried: 0,
            },
        );
        let loss = LossSet::parse(b"? a.txt\0".to_vec(), Vec::new(), |_| Ok(true));
        offer_force(&target, &answered, None, loss, &LockReading::Unlocked)
            .unwrap_or_else(|why| panic!("an offer: {why:?}"))
    }

    /// A 255-byte name, a 160-byte typed field and a wrong name at 40 columns and every short
    /// height from 6 rows: the body keeps a row to scroll in, the field stays one row of at most
    /// the pane's width with its typed end visible, and the whole name is the body's last lines
    /// then the fixed ones, in order.
    #[test]
    fn a_255_byte_name_and_a_160_byte_field_leave_the_body_a_row_and_the_name_whole() {
        let basename = "n".repeat(255);
        let offer = offer(&basename);
        let ui = UiState::new();
        let typed = format!("{}END", "t".repeat(157));
        for (input, mismatch) in [("", false), (typed.as_str(), false), (typed.as_str(), true)] {
            for height in 6_u16..=12 {
                let body = Rect::new(0, 2, 40, height);
                let page = force_page_height((&offer, input, mismatch), body, "\u{2026}");
                assert!(
                    page >= 1,
                    "height {height}, input {input:?}: no body row left"
                );
                let fixed = force_fixed_lines(&offer, input, mismatch, (40, "\u{2026}"));
                assert!(fixed.iter().all(|(line, _)| super::cell_width(line) <= 40));
                // One row for the field's content (plus its label's rows), never a wrapped field.
                let field_rows: Vec<&str> = fixed
                    .iter()
                    .map(|(line, _)| line.as_str())
                    .filter(|line| line.starts_with('[') || line.starts_with('\u{2026}'))
                    .collect();
                assert!(field_rows.len() <= 1, "{field_rows:?}");
                if !input.is_empty() {
                    assert!(
                        fixed.iter().any(|(line, _)| line.ends_with("END]")),
                        "the end of what was typed stays visible: {fixed:?}"
                    );
                }
            }
            // The name, whole and in order: the body's tail then the fixed name rows.
            let (name, split) = force_name_lines(&offer, 40);
            let mut seen: Vec<String> = force_page_lines(&ui, &offer, 40)
                .into_iter()
                .rev()
                .take(split)
                .collect();
            seen.reverse();
            seen.extend(
                force_fixed_lines(&offer, input, mismatch, (40, "\u{2026}"))
                    .into_iter()
                    .take(name.len() - split)
                    .map(|(line, _)| line),
            );
            assert_eq!(seen.concat(), basename);
        }
    }

    /// A short name behaves as before: all of it fixed above the field, nothing added to the body,
    /// and a wrong name's sentence whole.
    #[test]
    fn a_short_name_stays_fixed_above_the_field_and_the_refusal_is_whole() {
        let offer = offer("repo-feat");
        let (name, split) = force_name_lines(&offer, 40);
        assert_eq!((name.len(), split), (1, 0));
        let fixed = force_fixed_lines(&offer, "repo", true, (40, "\u{2026}"));
        let lines: Vec<&str> = fixed.iter().map(|(line, _)| line.as_str()).collect();
        assert_eq!(
            lines,
            [
                "repo-feat",
                "Type the worktree's name to delete it:",
                "[repo]",
                "type \"repo-feat\" to delete it",
            ]
        );
    }

    /// A clean prune's per-registration result is listed under the notices — wrapped, indented —
    /// while the list still says nothing is degraded.
    #[test]
    fn the_notices_list_shows_the_last_prunes_registrations_without_calling_it_degraded() {
        let mut ui = UiState::new();
        ui.settle_prune_report(Some(crate::state::PruneReportView {
            summary: "Pruned 1 registrations".to_owned(),
            lines: vec!["pruned /w/short".to_owned()],
        }));
        let lines = super::notices_page_lines(&crate::notice::Notices::none(), &ui, 30);
        assert_eq!(lines[0], "nothing is degraded");
        assert!(
            lines.contains(&"last prune — Pruned 1".to_owned()),
            "{lines:?}"
        );
        assert!(
            lines.iter().any(|line| line == "   pruned /w/short"),
            "{lines:?}"
        );
        ui.settle_prune_report(None);
        let lines = super::notices_page_lines(&crate::notice::Notices::none(), &ui, 30);
        assert_eq!(lines, ["nothing is degraded"]);
    }
}
