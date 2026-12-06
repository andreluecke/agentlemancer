//! The Spell file's input surface (ADR-0057): the Answer form under the retained list — a
//! one-line text field or a picker with its value block — and the three small modes around it
//! (`Checking`, `Refused`). Keyboard-only; no I/O.

use agentlemancer_core::domain::InertText;
use agentlemancer_core::lexicon::Words;
use agentlemancer_core::spell::{INPUT_MAX_CHARS, SpellId};
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::{Modifier, Style};
use ratatui::text::Span;

use super::{SpellbookAction, SpellbookState, draw_list};
use crate::render::display_cells;
use crate::theme::{Design, RoleName, SELECTION_MARKER};

/// Rows of the value block at most.
const VALUE_ROWS_MAX: usize = 4;
/// The value block's label column (`value: `).
const VALUE_LABEL_CELLS: usize = 7;

/// What one Input asks for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FormInputKind {
    /// A one-line text field.
    Text,
    /// A picker over these values.
    Choices(Vec<String>),
}

/// One question of the form.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FormInput {
    /// The label, raw; drawn only inert.
    pub label: String,
    /// Text or choices.
    pub kind: FormInputKind,
}

/// Why the last key did nothing (N1, N2).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FormNote {
    /// `enter` on an empty field (N1).
    Empty,
    /// A 1025th character (N2).
    TooLong,
}

/// The form: the Inputs, the Answers given so far and the one being asked.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AnswerForm {
    /// The Spell file being cast.
    pub spell: SpellId,
    /// The authored name (drawn as the title, inert).
    pub title: String,
    /// The frozen context line, already worded (inert parts minted by the shell).
    pub context: String,
    /// The Inputs, in declaration order.
    pub inputs: Vec<FormInput>,
    /// The Input being asked.
    pub index: usize,
    /// The Answers given so far, raw.
    pub answers: Vec<String>,
    /// The current text field.
    pub text: String,
    /// The current picker row.
    pub choice: usize,
    /// First visible row of the value block.
    pub value_scroll: usize,
    /// Why the last key did nothing.
    pub note: Option<FormNote>,
}

impl AnswerForm {
    /// A form at its first Input.
    #[must_use]
    pub fn new(spell: SpellId, title: String, context: String, inputs: Vec<FormInput>) -> Self {
        Self {
            spell,
            title,
            context,
            inputs,
            index: 0,
            answers: Vec::new(),
            text: String::new(),
            choice: 0,
            value_scroll: 0,
            note: None,
        }
    }

    fn last(&self) -> bool {
        self.index + 1 >= self.inputs.len()
    }

    fn current(&self) -> Option<&FormInput> {
        self.inputs.get(self.index)
    }

    /// The picker's current value.
    fn current_value(&self) -> Option<&str> {
        match &self.current()?.kind {
            FormInputKind::Choices(values) => values.get(self.choice).map(String::as_str),
            FormInputKind::Text => None,
        }
    }

    /// Records `answer` and goes on; `Some` with every Answer after the last one.
    fn accept(&mut self, answer: String) -> Option<Vec<String>> {
        self.answers.push(answer);
        self.index += 1;
        self.text.clear();
        self.choice = 0;
        self.value_scroll = 0;
        self.note = None;
        (self.index >= self.inputs.len()).then(|| self.answers.clone())
    }
}

/// The value block's rows for `value`, `row_cells` wide: `escape_debug` of every character, laid
/// out so an escape sequence is never split (ADR-0057).
#[must_use]
pub fn value_rows(value: &str, row_cells: usize) -> Vec<String> {
    let row_cells = row_cells.max(1);
    let mut rows = vec![String::new()];
    let mut used = 0_usize;
    for ch in value.chars() {
        let unit: String = ch.escape_debug().collect();
        let cells = usize::from(display_cells(&unit)).max(1);
        if used + cells > row_cells && used > 0 {
            rows.push(String::new());
            used = 0;
        }
        if let Some(row) = rows.last_mut() {
            row.push_str(&unit);
        }
        used += cells;
    }
    rows
}

/// One key in the form (ADR-0057).
pub(super) fn handle_form_key(
    state: &mut SpellbookState,
    form: &mut AnswerForm,
    key: KeyEvent,
) -> SpellbookAction {
    if key
        .modifiers
        .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT)
    {
        return SpellbookAction::Ignored;
    }
    let Some(kind) = form.current().map(|input| input.kind.clone()) else {
        return SpellbookAction::Ignored;
    };
    if key.code == KeyCode::Esc {
        return SpellbookAction::CancelCast;
    }
    match kind {
        FormInputKind::Text => match key.code {
            KeyCode::Char('\0') => SpellbookAction::Ignored,
            KeyCode::Char(ch) => {
                if form.text.chars().count() >= INPUT_MAX_CHARS {
                    form.note = Some(FormNote::TooLong);
                } else {
                    form.text.push(ch);
                    form.note = None;
                }
                SpellbookAction::Handled
            }
            KeyCode::Backspace => {
                form.text.pop();
                form.note = None;
                SpellbookAction::Handled
            }
            KeyCode::Enter => {
                if form.text.is_empty() {
                    form.note = Some(FormNote::Empty);
                    return SpellbookAction::Handled;
                }
                let answer = std::mem::take(&mut form.text);
                finish(form, answer)
            }
            _ => SpellbookAction::Ignored,
        },
        FormInputKind::Choices(values) => match key.code {
            KeyCode::Down | KeyCode::Char('j') => {
                form.choice = (form.choice + 1).min(values.len().saturating_sub(1));
                form.value_scroll = 0;
                SpellbookAction::Handled
            }
            KeyCode::Up | KeyCode::Char('k') => {
                form.choice = form.choice.saturating_sub(1);
                form.value_scroll = 0;
                SpellbookAction::Handled
            }
            KeyCode::PageDown | KeyCode::PageUp => {
                let rows = form.current_value().map_or(0, |value| {
                    value_rows(
                        value,
                        usize::from(state.width).saturating_sub(VALUE_LABEL_CELLS),
                    )
                    .len()
                });
                let window = value_window(state.viewport_height);
                if rows <= window {
                    return SpellbookAction::Ignored;
                }
                let last_window = rows - window;
                form.value_scroll = if key.code == KeyCode::PageDown {
                    (form.value_scroll + window).min(last_window)
                } else {
                    form.value_scroll.saturating_sub(window)
                };
                SpellbookAction::Handled
            }
            KeyCode::Enter => {
                let Some(value) = values.get(form.choice).cloned() else {
                    return SpellbookAction::Ignored;
                };
                finish(form, value)
            }
            _ => SpellbookAction::Ignored,
        },
    }
}

fn finish(form: &mut AnswerForm, answer: String) -> SpellbookAction {
    let spell = form.spell.clone();
    match form.accept(answer) {
        Some(answers) => SpellbookAction::Answered { spell, answers },
        None => SpellbookAction::Handled,
    }
}

/// `text` cut to `width` cells with a trailing `…` when it does not fit.
fn cut(text: &str, width: usize) -> String {
    if usize::from(display_cells(text)) <= width {
        return text.to_owned();
    }
    let mut out = String::new();
    let mut used = 0;
    for grapheme in Span::raw(text).styled_graphemes(Style::default()) {
        let cells = usize::from(display_cells(grapheme.symbol));
        if used + cells + 1 > width {
            break;
        }
        out.push_str(grapheme.symbol);
        used += cells;
    }
    out.push('…');
    out
}

/// The last cells of `text` that fit in `width`, grapheme-whole.
fn tail(text: &str, width: usize) -> String {
    let span = Span::raw(text);
    let graphemes: Vec<&str> = span
        .styled_graphemes(Style::default())
        .map(|grapheme| grapheme.symbol)
        .collect();
    let mut used = 0;
    let mut start = graphemes.len();
    while start > 0 {
        let cells = usize::from(display_cells(graphemes[start - 1]));
        if used + cells > width {
            break;
        }
        used += cells;
        start -= 1;
    }
    graphemes[start..].concat()
}

/// One row of the form with the priority it is dropped by (lowest first) when the body is short.
struct FormRow {
    text: String,
    style: Style,
    priority: u8,
}

fn note_text(note: FormNote, words: Words) -> &'static str {
    match (note, words) {
        (FormNote::Empty, Words::Necromancer) => "type an answer first — esc cancels the cast",
        (FormNote::Empty, Words::Plain) => "type an answer first — esc cancels",
        (FormNote::TooLong, _) => "at most 1024 characters",
    }
}

fn keys_for(form: &AnswerForm, words: Words) -> &'static str {
    let Some(input) = form.current() else {
        return "";
    };
    let last = form.last();
    match (&input.kind, last, words) {
        (FormInputKind::Text, false, _) => "type the answer  enter next  esc cancel",
        (FormInputKind::Text, true, Words::Necromancer) => {
            "type the answer  enter cast  esc cancel"
        }
        (FormInputKind::Text, true, Words::Plain) => "type the answer  enter send  esc cancel",
        (FormInputKind::Choices(_), false, _) => "j/k pick  enter choose  esc cancel",
        (FormInputKind::Choices(_), true, Words::Necromancer) => "j/k pick  enter cast  esc cancel",
        (FormInputKind::Choices(_), true, Words::Plain) => "j/k pick  enter send  esc cancel",
    }
}

/// The key row of `state`'s form-ish modes.
pub(super) fn keys_for_mode(state: &SpellbookState, words: Words) -> Option<&'static str> {
    match &state.mode {
        super::SpellbookMode::Answering(form) => Some(keys_for(form, words)),
        super::SpellbookMode::Checking { .. } | super::SpellbookMode::CheckingKey { .. } => {
            Some("esc cancel")
        }
        super::SpellbookMode::Refused { .. } => Some("esc back"),
        super::SpellbookMode::List
        | super::SpellbookMode::Transcript
        | super::SpellbookMode::Input { .. } => None,
    }
}

/// How many value rows one picker shows at once in a body `height` rows tall: at most
/// [`VALUE_ROWS_MAX`], and never more than stay on screen beside the selected choice and the
/// paging note, which outrank every value row when rows are dropped — so the window is always
/// one contiguous run and its note names exactly the rows drawn.
fn value_window(height: usize) -> usize {
    VALUE_ROWS_MAX.min(height.saturating_sub(2).max(1))
}

/// The form's rows, top to bottom, for a body `width` wide.
fn form_rows(
    form: &AnswerForm,
    width: usize,
    height: usize,
    words: Words,
    design: &Design,
) -> Vec<FormRow> {
    let danger = Style::default().fg(design.theme().color(RoleName::RoleDanger));
    let plain = Style::default();
    let selected = Style::default().fg(design.theme().color(RoleName::TextSelected));
    let Some(input) = form.current() else {
        return Vec::new();
    };
    let mut rows = vec![
        FormRow {
            text: cut(&form.context, width),
            style: plain,
            priority: 2,
        },
        FormRow {
            text: cut(
                &format!(
                    "{} ({} of {})",
                    InertText::from_untrusted(&input.label).as_str(),
                    form.index + 1,
                    form.inputs.len()
                ),
                width,
            ),
            style: plain,
            priority: 4,
        },
    ];
    let mut note = form.note.map(|note| note_text(note, words).to_owned());
    match &input.kind {
        FormInputKind::Text => {
            let inert = InertText::from_untrusted(&form.text);
            let line = format!("{SELECTION_MARKER}{}", inert.as_str());
            let text = if usize::from(display_cells(&line)) > width {
                format!(
                    "{SELECTION_MARKER}…{}",
                    tail(inert.as_str(), width.saturating_sub(3))
                )
            } else {
                line
            };
            rows.push(FormRow {
                text,
                style: selected,
                priority: 9,
            });
        }
        FormInputKind::Choices(values) => {
            for (at, value) in values.iter().enumerate() {
                let marker = if at == form.choice {
                    SELECTION_MARKER
                } else {
                    "  "
                };
                rows.push(FormRow {
                    text: cut(
                        &format!(
                            "{marker}{}",
                            // A tab is inert structure to `InertText` but takes no cell: a picker row
                            // draws it as its visible picture so two values never look alike.
                            InertText::from_untrusted(value).as_str().replace('\t', "␉")
                        ),
                        width,
                    ),
                    style: if at == form.choice { selected } else { plain },
                    priority: if at == form.choice { 9 } else { 5 },
                });
            }
            let value = form.current_value().unwrap_or_default();
            let all = value_rows(value, width.saturating_sub(VALUE_LABEL_CELLS));
            let shown = all.len().min(value_window(height));
            let first = form.value_scroll.min(all.len() - shown);
            if all.len() > shown {
                note = Some(format!(
                    "value rows {}-{} of {} — pgdn/pgup",
                    first + 1,
                    first + shown,
                    all.len()
                ));
            }
            for (at, row) in all.iter().skip(first).take(shown).enumerate() {
                rows.push(FormRow {
                    text: if at == 0 {
                        format!("value: {row}")
                    } else {
                        format!("{}{row}", " ".repeat(VALUE_LABEL_CELLS))
                    },
                    style: plain,
                    priority: if at == 0 { 7 } else { 6 },
                });
            }
        }
    }
    let has_note = note.is_some();
    rows.push(FormRow {
        text: note.unwrap_or_default(),
        style: danger,
        priority: if has_note { 8 } else { 3 },
    });
    rows
}

/// Draws the Spell file modes' body: the retained list above, the form (or the one line, or the
/// refusal) bottom-aligned below it.
pub(super) fn draw_form_body(
    buffer: &mut Buffer,
    body: Rect,
    state: &SpellbookState,
    words: Words,
    design: &Design,
) {
    let width = usize::from(body.width);
    let height = usize::from(body.height);
    let danger = Style::default().fg(design.theme().color(RoleName::RoleDanger));
    let mut lower: Vec<(String, Style)> = Vec::new();
    match &state.mode {
        super::SpellbookMode::Answering(form) => {
            let mut rows = form_rows(form, width, height, words, design);
            while rows.len() > height {
                let Some(drop) = rows
                    .iter()
                    .enumerate()
                    .min_by_key(|(at, row)| (row.priority, *at))
                    .map(|(at, _)| at)
                else {
                    break;
                };
                rows.remove(drop);
            }
            lower = rows.into_iter().map(|row| (row.text, row.style)).collect();
        }
        super::SpellbookMode::Checking { text, .. } => {
            lower.push((cut(text, width), Style::default()));
        }
        super::SpellbookMode::CheckingKey { key } => {
            let glyphs = design.glyphs();
            let text = format!("checking key {}…", key.digit());
            lower.push((cut(&glyphs.tier_prose(&text), width), Style::default()));
        }
        super::SpellbookMode::Refused {
            heading,
            lines,
            file,
            ..
        } => {
            let mut wrapped: Vec<String> = Vec::new();
            for line in std::iter::once(heading).chain(lines.iter()) {
                wrapped.extend(wrap(line, width));
            }
            if wrapped.len() > height {
                let kept = height.saturating_sub(1);
                let more = wrapped.len() - kept;
                wrapped.truncate(kept);
                wrapped.push(cut(
                    &format!(
                        "+{more} more — gentle spell check {}",
                        InertText::from_untrusted(file).as_str()
                    ),
                    width,
                ));
            }
            lower = wrapped.into_iter().map(|line| (line, danger)).collect();
        }
        super::SpellbookMode::List
        | super::SpellbookMode::Transcript
        | super::SpellbookMode::Input { .. } => {}
    }
    let lower_height = u16::try_from(lower.len().min(height)).unwrap_or(body.height);
    let list_height = body.height - lower_height;
    draw_list(
        buffer,
        Rect::new(body.x, body.y, body.width, list_height),
        state,
        words,
        design,
    );
    for (at, (text, style)) in lower.iter().enumerate() {
        let Ok(offset) = u16::try_from(at) else {
            break;
        };
        buffer.set_stringn(
            body.x,
            body.y + list_height + offset,
            text,
            width,
            style.remove_modifier(Modifier::BOLD),
        );
    }
}

/// `text` broken into rows of at most `width` cells, at spaces where it can.
pub(super) fn wrap(text: &str, width: usize) -> Vec<String> {
    let mut paragraph = Vec::new();
    let mut line = String::new();
    for word in text.split(' ') {
        let joined = if line.is_empty() {
            word.to_owned()
        } else {
            format!("{line} {word}")
        };
        if usize::from(display_cells(&joined)) <= width || line.is_empty() {
            line = joined;
        } else {
            paragraph.push(std::mem::take(&mut line));
            word.clone_into(&mut line);
        }
        while usize::from(display_cells(&line)) > width && width > 0 {
            let head = tail_split(&line, width);
            paragraph.push(head.0);
            line = head.1;
        }
    }
    paragraph.push(line);
    paragraph
}

/// `text` split after the longest grapheme-whole prefix of at most `width` cells.
fn tail_split(text: &str, width: usize) -> (String, String) {
    let mut head = String::new();
    let mut used = 0;
    let mut rest = String::new();
    let mut full = false;
    for grapheme in Span::raw(text).styled_graphemes(Style::default()) {
        let cells = usize::from(display_cells(grapheme.symbol));
        if !full && used + cells <= width.max(1) {
            head.push_str(grapheme.symbol);
            used += cells;
        } else {
            full = true;
            rest.push_str(grapheme.symbol);
        }
    }
    (head, rest)
}

#[cfg(test)]
mod tests {
    use super::*;
    use agentlemancer_core::spell::{SpellContext, SpellFolder, SpellbookSnapshot};
    use crossterm::event::KeyEventKind;
    use std::path::{Path, PathBuf};

    fn key(code: KeyCode) -> KeyEvent {
        KeyEvent::new(code, KeyModifiers::NONE)
    }

    fn state() -> SpellbookState {
        SpellbookState::from_snapshot(
            SpellbookSnapshot::Absent {
                folder: SpellFolder::from_untrusted(Path::new("/spells")),
            },
            SpellContext::default(),
            None,
        )
    }

    fn form(inputs: Vec<FormInput>) -> AnswerForm {
        AnswerForm::new(
            SpellId::new(PathBuf::from("/spells/x.toml")),
            "X".to_owned(),
            "Crypt: proj".to_owned(),
            inputs,
        )
    }

    fn text(label: &str) -> FormInput {
        FormInput {
            label: label.to_owned(),
            kind: FormInputKind::Text,
        }
    }

    fn pick(values: &[&str]) -> FormInput {
        FormInput {
            label: "Pick".to_owned(),
            kind: FormInputKind::Choices(values.iter().map(|v| (*v).to_owned()).collect()),
        }
    }

    fn press(form: &mut AnswerForm, code: KeyCode) -> SpellbookAction {
        let mut state = state();
        state.width = 40;
        handle_form_key(&mut state, form, key(code))
    }

    #[test]
    fn a_text_field_takes_characters_refuses_empty_and_goes_on_only_with_enter() {
        let mut form = form(vec![text("A"), text("B")]);
        assert_eq!(press(&mut form, KeyCode::Enter), SpellbookAction::Handled);
        assert_eq!(form.note, Some(FormNote::Empty));
        for ch in ['f', 'Ψ', ' '] {
            press(&mut form, KeyCode::Char(ch));
        }
        assert_eq!(form.text, "fΨ ");
        press(&mut form, KeyCode::Backspace);
        assert_eq!(press(&mut form, KeyCode::Enter), SpellbookAction::Handled);
        assert_eq!(
            (form.index, form.answers.clone()),
            (1, vec!["fΨ".to_owned()])
        );
        // Backspace in the next field never reaches the earlier Answer.
        press(&mut form, KeyCode::Backspace);
        assert_eq!(form.answers, ["fΨ"]);
        press(&mut form, KeyCode::Char('x'));
        assert_eq!(
            press(&mut form, KeyCode::Enter),
            SpellbookAction::Answered {
                spell: SpellId::new(PathBuf::from("/spells/x.toml")),
                answers: vec!["fΨ".to_owned(), "x".to_owned()],
            }
        );
    }

    #[test]
    fn the_thousand_and_twenty_fifth_character_is_refused_and_ctrl_or_alt_do_nothing() {
        let mut form = form(vec![text("A")]);
        form.text = "x".repeat(INPUT_MAX_CHARS);
        press(&mut form, KeyCode::Char('y'));
        assert_eq!(form.text.chars().count(), INPUT_MAX_CHARS);
        assert_eq!(form.note, Some(FormNote::TooLong));
        let mut state = state();
        let mut ctrl = key(KeyCode::Char('q'));
        ctrl.modifiers = KeyModifiers::CONTROL;
        ctrl.kind = KeyEventKind::Press;
        assert_eq!(
            handle_form_key(&mut state, &mut form, ctrl),
            SpellbookAction::Ignored
        );
        assert_eq!(press(&mut form, KeyCode::Esc), SpellbookAction::CancelCast);
    }

    #[test]
    fn a_picker_starts_on_its_first_value_clamps_at_both_ends_and_needs_enter() {
        let mut form = form(vec![pick(&["a", "b", "c"])]);
        press(&mut form, KeyCode::Char('k'));
        assert_eq!(form.choice, 0);
        for _ in 0..5 {
            press(&mut form, KeyCode::Char('j'));
        }
        assert_eq!(form.choice, 2);
        assert_eq!(
            press(&mut form, KeyCode::Char('1')),
            SpellbookAction::Ignored
        );
        assert_eq!(form.index, 0, "a digit accepts nothing");
        press(&mut form, KeyCode::Up);
        assert_eq!(
            press(&mut form, KeyCode::Enter),
            SpellbookAction::Answered {
                spell: SpellId::new(PathBuf::from("/spells/x.toml")),
                answers: vec!["b".to_owned()],
            }
        );
    }

    #[test]
    fn the_value_block_never_splits_an_escape_and_pages_by_its_height() {
        assert_eq!(value_rows("abc", 10), ["abc"]);
        let rows = value_rows("a\tb\u{1b}c", 4);
        assert_eq!(rows, ["a\\tb", "\\u{1b}", "c"], "{rows:?}");
        let long = "x".repeat(40);
        assert_eq!(value_rows(&long, 33).len(), 2);

        let mut form = form(vec![pick(&["short", &"\t".repeat(40)])]);
        form.choice = 1;
        let mut state = state();
        state.width = 17;
        state.viewport_height = 24;
        // 40 tabs escape to 80 cells: 10 rows of 10 cells.
        assert_eq!(value_rows(&"\t".repeat(40), 10).len(), 8);
        handle_form_key(&mut state, &mut form, key(KeyCode::PageDown));
        assert_eq!(form.value_scroll, 4);
        handle_form_key(&mut state, &mut form, key(KeyCode::PageDown));
        assert_eq!(form.value_scroll, 4, "clamped so the window stays full");
        handle_form_key(&mut state, &mut form, key(KeyCode::PageUp));
        assert_eq!(form.value_scroll, 0);
        form.choice = 0;
        assert_eq!(
            handle_form_key(&mut state, &mut form, key(KeyCode::PageDown)),
            SpellbookAction::Ignored,
            "a value that fits has no window"
        );
    }

    /// F-19: the picker pages the value rows that actually fit: one contiguous run whose note
    /// names exactly the rows drawn, at every body height down to a single row.
    #[test]
    fn a_tiny_body_shows_one_contiguous_value_window_and_a_note_that_names_it() {
        let value = "x".repeat(200);
        for (height, window) in [(9_u16, 4_usize), (7, 4), (5, 3), (3, 1)] {
            let mut form = form(vec![pick(&["short", &value])]);
            form.choice = 1;
            let mut state = state();
            state.width = 40;
            state.viewport_height = usize::from(height);
            state.mode = super::super::SpellbookMode::Answering(Box::new(form));
            let body = Rect::new(0, 0, 40, height);
            let mut buffer = Buffer::empty(body);
            draw_form_body(&mut buffer, body, &state, Words::Plain, &Design::default());
            let lines: Vec<String> = (0..height)
                .map(|y| {
                    (0..40)
                        .map(|x| buffer[(x, y)].symbol())
                        .collect::<String>()
                        .trim_end()
                        .to_owned()
                })
                .collect();
            let is_value =
                |line: &String| line.starts_with("value: ") || line.starts_with("       x");
            let shown = lines.iter().filter(|line| is_value(line)).count();
            assert_eq!(shown, window, "height {height}: {lines:?}");
            let first = lines.iter().position(|line| line.starts_with("value: "));
            assert!(
                first.is_some(),
                "height {height}: the first value row stays: {lines:?}"
            );
            let at = first.unwrap_or_default();
            assert!(
                lines[at..at + window].iter().all(is_value),
                "height {height}: contiguous: {lines:?}"
            );
            let note = format!("value rows 1-{window} of 7");
            assert!(
                lines.iter().any(|line| line.contains(&note)),
                "height {height}: {note}: {lines:?}"
            );
        }
    }
}
