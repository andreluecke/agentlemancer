//! Keyboard-only Spellbook list and transcript surface.
//!
//! The shell supplies a frozen discovery/context snapshot and run observations. This module
//! changes only ephemeral selection/scroll state and returns actions; it performs no I/O.

mod form;

pub use form::{AnswerForm, FormInput, FormInputKind, FormNote, value_rows};

use agentlemancer_core::domain::InertText;
use agentlemancer_core::lexicon::{Term, Words};
use agentlemancer_core::spell::catalog::{
    CatalogFile, FolderObservation, GlyphSlot, KeyClaim, SpellCatalog, SpellKey, SpellMark,
};
use agentlemancer_core::spell::{
    INPUT_MAX_CHARS, InputProblem, OutputCompleteness, SpellAttribution, SpellEntry, SpellHeader,
    SpellId, SpellInput, SpellLabel, SpellName, SpellOutcome, SpellRefusal, SpellStream,
    Transcript,
};
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::{Modifier, Style};
use ratatui::widgets::{Paragraph, Widget, Wrap};

use crate::state::FooterMessage;
use crate::theme::{Design, Glyphs, RoleName};

/// One selectable Spellbook row; the vouched-for built-in cannot be confused with user code.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SpellbookRow {
    /// Built-in typed Summon action, always first.
    Summon,
    /// User-owned executable or its typed non-castable refusal.
    Spell(SpellEntry),
}

/// Which of the Spellbook's two views is visible.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SpellbookMode {
    /// Built-in plus discovered user entries.
    List,
    /// Current or most recently completed run's retained transcript.
    Transcript,
    /// The one-line field a Spell with an `# agentlemancer: input` header asks before it is cast
    /// (`ADR-0045`).
    Input {
        /// The Spell the line is for.
        spell: agentlemancer_core::spell::SpellId,
        /// The Spell's label, raw; drawn only inert.
        label: SpellLabel,
        /// The characters typed so far.
        line: String,
        /// Why the last `enter` or key did nothing, when it did nothing.
        note: Option<String>,
    },
    /// A Spell file's check is running off the UI thread: `text` is the bottom line (X1).
    Checking {
        /// The Spell file being checked.
        spell: agentlemancer_core::spell::SpellId,
        /// `checking <file>…` or `checking the answers…`, already worded.
        text: String,
    },
    /// A Spell file's Inputs, asked one at a time under the retained list (ADR-0057).
    Answering(Box<AnswerForm>),
    /// A digit's check is running off the UI thread (X1k): the scan has not said which file the key
    /// means yet.
    CheckingKey {
        /// The digit pressed.
        key: SpellKey,
    },
    /// A cast that did not start: the heading and findings under the retained list.
    Refused {
        /// The Spell file.
        spell: agentlemancer_core::spell::SpellId,
        /// The file's name, for the `gentle spell check` hint.
        file: String,
        /// The first line, already worded.
        heading: String,
        /// The lines under it (findings), already worded.
        lines: Vec<String>,
    },
}

/// Ephemeral state for one whole-sidebar Spellbook overlay.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SpellbookState {
    /// Current view.
    pub mode: SpellbookMode,
    /// Rows with Summon structurally first.
    pub rows: Vec<SpellbookRow>,
    /// Selected row index, clamped to the row set.
    pub selected: usize,
    /// First transcript line visible; opening transcript mode starts pinned newest.
    pub scroll: usize,
    /// Last shell-supplied transcript body height, used by shared key dispatch for clamping.
    pub viewport_height: usize,
    /// Folder-level refusal drawn instead of a plausible empty list.
    pub refusal: Option<SpellRefusal>,
    /// Card-derived environment facts frozen when `S` opened this list.
    pub context: agentlemancer_core::spell::SpellContext,
    /// Exact folder the existing `s` path would use at that same instant.
    pub summon_folder: Option<std::path::PathBuf>,
    /// Bounded current-or-completed transcript projected by the shell for this open overlay.
    pub transcript: Option<Transcript>,
    /// Safe identity paired with `transcript`, used as transcript mode's title.
    pub transcript_name: Option<SpellName>,
    /// Outcome paired with `transcript` after terminal completion.
    pub outcome: Option<SpellOutcome>,
    /// A Spell file's account (T10–T15), drawn as the last lines of transcript mode.
    pub summary: Vec<String>,
    /// The overlay's width at the last key, for the form's value block and the account's row
    /// scroll (0 when never drawn).
    pub width: u16,
    /// The selected row's project as `n` reads it, frozen when `S` opened this list. Only the
    /// opening snapshot: a Spell file's cast does not take it — it derives its own context from
    /// the live selection at its initiation (`ADR-0057`); an executable Spell keeps the
    /// opening snapshot.
    pub project: Option<agentlemancer_core::spell::cast::SpellProject>,
    /// The catalog the rows were built from; `None` before the first scan answered (SB7).
    pub catalog: Option<SpellCatalog>,
    /// The executable's repository ask in flight: its id, `Some` from `S` until the answer.
    pub repo_pending: Option<u64>,
    /// No catalog has answered yet: the list is Summon alone and says so (SB7).
    pub reading: bool,
    /// The Spell the selection was on when a refreshed catalog did not list it: the selection sits on
    /// Summon while it is gone and returns to this Spell, by identity, when a later catalog lists it
    /// again. Cleared by any selection movement of the user's.
    pub displaced: Option<SpellId>,
}

/// Persistent footer projection of the shell-owned Spell run, containing no captured output.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum SpellFooter {
    /// No Spell has run in this agentlemancer process.
    #[default]
    None,
    /// One Spell is in flight.
    Running(SpellName),
    /// A Spell file is being checked (FT1).
    Checking(SpellName),
    /// A Spell file's Inputs are being answered (FT2).
    Answering {
        /// The authored name.
        name: SpellName,
        /// Its key and glyph.
        mark: SpellMark,
    },
    /// A Spell file's Step is in flight (FT3).
    Step {
        /// The authored name.
        name: SpellName,
        /// Its key and glyph.
        mark: SpellMark,
        /// The 1-based Step.
        at: usize,
        /// How many Steps.
        of: usize,
        /// The kind's spelling.
        kind: &'static str,
    },
    /// The final focus is being applied to a finished Spell's pane (FT9).
    Focusing {
        /// The authored name.
        name: SpellName,
        /// Its key and glyph.
        mark: SpellMark,
        /// The pane being brought to the front.
        pane: u64,
    },
    /// The survival observation after a stop (FT8).
    Observing {
        /// The authored name.
        name: SpellName,
        /// Its key and glyph.
        mark: SpellMark,
    },
    /// A Spell file's cast settled (FT4–FT7).
    Settled {
        /// The settled account.
        record: agentlemancer_core::spell::steps::StepsRecord,
        /// Its key and glyph.
        mark: SpellMark,
    },
    /// The most recent spawned Spell reached its terminal outcome.
    Completed {
        /// Safe filename presentation.
        name: SpellName,
        /// Independent terminal, startup, and output-completeness facts.
        outcome: SpellOutcome,
    },
}

/// Composes the persistent run projection in both forms used by the ordinary footer budget.
///
/// `None` has no clause to add. Running and completed projections contain only the safe Spell
/// name and typed lifecycle prose; captured output remains transcript-only. The caller combines
/// this lower-priority status with the existing flash/notice/hint message before wrapping, so a
/// Spell never replaces a refusal, remedy, news clause, or notice badge.
#[must_use]
pub fn spell_footer_message(footer: &SpellFooter, words: Words) -> Option<FooterMessage> {
    match footer {
        SpellFooter::None => None,
        SpellFooter::Running(name) => {
            let text = match words {
                Words::Necromancer => format!("Spell '{}' is running", name.as_str()),
                Words::Plain => format!("script '{}' is running", name.as_str()),
            };
            Some(FooterMessage::same(text))
        }
        SpellFooter::Checking(name) => Some(FooterMessage::same(format!(
            "{} '{}' · checking",
            Term::Spell.display(words),
            name.as_str()
        ))),
        SpellFooter::Answering { name, .. } => Some(FooterMessage::same(format!(
            "{} '{}' · answering",
            Term::Spell.display(words),
            name.as_str()
        ))),
        SpellFooter::Step {
            name, at, of, kind, ..
        } => Some(FooterMessage::same(format!(
            "{} '{}' · step {at}/{of}: {kind}",
            Term::Spell.display(words),
            name.as_str()
        ))),
        SpellFooter::Focusing { name, pane, .. } => Some(FooterMessage::same(format!(
            "{} '{}' · focusing pane {pane}",
            Term::Spell.display(words),
            name.as_str()
        ))),
        SpellFooter::Observing { name, .. } => Some(FooterMessage::same(format!(
            "{} '{}' · looking at what is left",
            Term::Spell.display(words),
            name.as_str()
        ))),
        SpellFooter::Settled { record, .. } => {
            let full = record.outcome_line(words, true)?;
            let compact = record.outcome_line(words, false)?;
            Some(FooterMessage::tiered(full, compact))
        }
        SpellFooter::Completed { name, outcome } => Some(FooterMessage::tiered(
            outcome.full_in(name, words),
            outcome.compact_in(name, words),
        )),
    }
}

/// The one bounded Spell line of the footer, `width` cells wide at most (ADR-0058): a Spell file's
/// states carry its Glyph slot (two cells) and a separating space before S1's sentence, which a finished
/// cast draws in full where `slot + space + sentence` fits and compact otherwise, cut by the tier's mark.
/// A state with no mark — a check not yet read, an executable — draws its compact sentence alone.
#[must_use]
pub fn spell_footer_line(
    footer: &SpellFooter,
    words: Words,
    glyphs: Glyphs,
    width: u16,
) -> Option<String> {
    let message = spell_footer_message(footer, words)?;
    let mark = match footer {
        SpellFooter::Answering { mark, .. }
        | SpellFooter::Step { mark, .. }
        | SpellFooter::Focusing { mark, .. }
        | SpellFooter::Observing { mark, .. }
        | SpellFooter::Settled { mark, .. } => Some(mark),
        SpellFooter::None
        | SpellFooter::Running(_)
        | SpellFooter::Checking(_)
        | SpellFooter::Completed { .. } => None,
    };
    let Some(mark) = mark else {
        let compact = glyphs.tier_prose(&message.compact);
        return Some(crate::render::truncate_in(&compact, width, glyphs));
    };
    let slot = glyphs.spell_slot(Some(mark));
    let room = width.saturating_sub(3);
    let full = glyphs.tier_prose(&message.full);
    let sentence = if crate::render::display_cells(&full) <= room {
        full
    } else {
        glyphs.tier_prose(&message.compact)
    };
    Some(format!(
        "{slot} {}",
        crate::render::truncate_in(&sentence, room, glyphs)
    ))
}

impl SpellbookState {
    /// Builds the list from one frozen directory snapshot, always retaining Summon as row zero.
    #[must_use]
    pub fn from_snapshot(
        snapshot: agentlemancer_core::spell::SpellbookSnapshot,
        context: agentlemancer_core::spell::SpellContext,
        summon_folder: Option<std::path::PathBuf>,
    ) -> Self {
        let (entries, refusal) = match snapshot {
            agentlemancer_core::spell::SpellbookSnapshot::Absent { .. } => (Vec::new(), None),
            agentlemancer_core::spell::SpellbookSnapshot::Present { entries, .. } => {
                (entries, None)
            }
            agentlemancer_core::spell::SpellbookSnapshot::Refused(refusal) => {
                (Vec::new(), Some(refusal))
            }
        };
        let mut rows = Vec::with_capacity(entries.len().saturating_add(1));
        rows.push(SpellbookRow::Summon);
        rows.extend(entries.into_iter().map(SpellbookRow::Spell));
        Self::with_rows(rows, refusal, context, summon_folder, None)
    }

    /// Builds the list from the visible Spell catalog (ADR-0058): Summon, then the entries in the
    /// Spellbook's order. With no catalog yet the list is Summon alone and says it is reading (SB7).
    #[must_use]
    pub fn from_catalog(
        catalog: Option<&SpellCatalog>,
        context: agentlemancer_core::spell::SpellContext,
        summon_folder: Option<std::path::PathBuf>,
    ) -> Self {
        let (rows, refusal) =
            catalog.map_or_else(|| (vec![SpellbookRow::Summon], None), catalog_rows);
        let mut state = Self::with_rows(rows, refusal, context, summon_folder, catalog.cloned());
        state.reading = catalog.is_none();
        state
    }

    fn with_rows(
        rows: Vec<SpellbookRow>,
        refusal: Option<SpellRefusal>,
        context: agentlemancer_core::spell::SpellContext,
        summon_folder: Option<std::path::PathBuf>,
        catalog: Option<SpellCatalog>,
    ) -> Self {
        Self {
            mode: SpellbookMode::List,
            rows,
            selected: 0,
            scroll: 0,
            viewport_height: 1,
            refusal,
            context,
            summon_folder,
            transcript: None,
            transcript_name: None,
            outcome: None,
            summary: Vec::new(),
            width: 0,
            project: None,
            catalog,
            repo_pending: None,
            reading: false,
            displaced: None,
        }
    }

    /// Replaces the rows with a newer catalog's, in every mode, keeping the selection on the same
    /// entry by identity (Summon stays row 0). A catalog that lacks the selected entry moves the
    /// selection to Summon only while the entry is gone: it is remembered in `displaced` and the
    /// selection returns to it when a later catalog lists it again, so a transient gap in the
    /// folder's listing never leaves the user's choice on another row.
    pub fn refresh(&mut self, catalog: &SpellCatalog) {
        let wanted = self
            .displaced
            .take()
            .or_else(|| match self.rows.get(self.selected) {
                Some(SpellbookRow::Spell(entry)) => Some(entry.id.clone()),
                Some(SpellbookRow::Summon) | None => None,
            });
        let (rows, refusal) = catalog_rows(catalog);
        self.rows = rows;
        self.refusal = refusal;
        self.catalog = Some(catalog.clone());
        self.reading = false;
        let found = wanted.as_ref().and_then(|id| {
            self.rows
                .iter()
                .position(|row| matches!(row, SpellbookRow::Spell(entry) if &entry.id == id))
        });
        self.selected = found.unwrap_or(0);
        if found.is_none() {
            self.displaced = wanted;
        }
    }

    /// Selects the row of the Spell `id`, when the list has it (a cast's own row, by identity).
    pub fn select_spell(&mut self, id: &SpellId) {
        if let Some(at) = self
            .rows
            .iter()
            .position(|row| matches!(row, SpellbookRow::Spell(entry) if &entry.id == id))
        {
            self.selected = at;
            self.displaced = None;
        }
    }

    /// The catalog's record of a Spell file row, when the catalog has read it.
    #[must_use]
    pub fn file_of(&self, id: &SpellId) -> Option<&CatalogFile> {
        self.catalog.as_ref()?.files.get(id)
    }
    /// Enters transcript mode pinned to the newest retained line.
    pub fn show_transcript(
        &mut self,
        name: &SpellName,
        transcript: &Transcript,
        body_height: usize,
    ) {
        self.mode = SpellbookMode::Transcript;
        self.viewport_height = body_height.max(1);
        self.transcript_name = Some(name.clone());
        self.transcript = Some(transcript.clone());
        self.scroll = newest_for(
            self,
            transcript.lines().len(),
            body_height,
            usize::from(self.width),
        );
    }
}

/// What a digit key means (ADR-0058).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DigitFeedback {
    /// `0`: no Spell has that key (N4).
    Zero,
    /// A digit `1`–`9` with a modifier other than SHIFT (N5).
    Modified {
        /// The modifiers, spelled `ctrl`, `alt`, `super`, `hyper`, `meta` and joined by `+`.
        modifiers: String,
        /// The digit.
        key: SpellKey,
    },
}

impl DigitFeedback {
    /// The flash sentence in the configured vocabulary (N4, N5).
    #[must_use]
    pub fn words(&self, words: Words) -> String {
        let (cast, spell) = match words {
            Words::Necromancer => ("casts", Term::Spell.display(words)),
            Words::Plain => ("sends", Term::Spell.display(words)),
        };
        match self {
            Self::Zero => format!("0 {cast} nothing — a {spell}'s key is 1-9"),
            Self::Modified { modifiers, key } => {
                let digit = key.digit();
                let alone = match words {
                    Words::Necromancer => "cast",
                    Words::Plain => "send",
                };
                format!(
                    "{modifiers}+{digit} {cast} nothing — press {digit} alone to {alone} the {spell} with key {digit}"
                )
            }
        }
    }
}

/// A digit key, classified.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum DigitPress {
    /// An unmodified `1`–`9` (SHIFT tolerated, as every character binding does).
    Cast(SpellKey),
    /// Zero or a modified digit.
    Feedback(DigitFeedback),
}

/// What `ch` with `modifiers` means as a digit key; `None` for any other character.
pub(crate) fn digit_press(ch: char, modifiers: KeyModifiers) -> Option<DigitPress> {
    if ch == '0' {
        return Some(DigitPress::Feedback(DigitFeedback::Zero));
    }
    let key = SpellKey::from_char(ch)?;
    let held = modifiers.difference(KeyModifiers::SHIFT);
    if held.is_empty() {
        return Some(DigitPress::Cast(key));
    }
    let modifiers = [
        (KeyModifiers::CONTROL, "ctrl"),
        (KeyModifiers::ALT, "alt"),
        (KeyModifiers::SUPER, "super"),
        (KeyModifiers::HYPER, "hyper"),
        (KeyModifiers::META, "meta"),
    ]
    .into_iter()
    .filter(|(flag, _)| held.contains(*flag))
    .map(|(_, name)| name)
    .collect::<Vec<_>>()
    .join("+");
    Some(DigitPress::Feedback(DigitFeedback::Modified {
        modifiers,
        key,
    }))
}

/// Effect requested by one Spellbook/sidebar key; execution remains in the shell.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SpellbookAction {
    /// Nothing is bound in this mode.
    Ignored,
    /// State changed locally and needs redraw only.
    Handled,
    /// Open the Spellbook from the bare sidebar, freezing selection in the shell.
    Open,
    /// Close the list overlay.
    Close,
    /// Open the existing typed Summon picker at the folder frozen from the ordinary `s` path.
    Summon(std::path::PathBuf),
    /// The ordinary `s` path had no selected folder at Spellbook-open time.
    SummonUnavailable,
    /// Revalidate and cast this exact raw-path row, with the line typed for it when its header
    /// asks for one.
    Cast {
        /// The row.
        spell: agentlemancer_core::spell::SpellId,
        /// The validated line, `None` for a Spell without the header.
        input: Option<SpellInput>,
    },
    /// Keep the list open and draw this typed no-child refusal.
    Refuse(SpellRefusal),
    /// Begin casting this Spell file: reserve, freeze the context and check it off the UI thread
    /// (ADR-0057).
    Begin {
        /// The row.
        spell: agentlemancer_core::spell::SpellId,
    },
    /// Every Input of a Spell file is answered, in declaration order.
    Answered {
        /// The Spell file.
        spell: agentlemancer_core::spell::SpellId,
        /// One raw Answer per Input.
        answers: Vec<String>,
    },
    /// `esc` in `Checking` or `Answering`: cancel the whole cast.
    CancelCast,
    /// Cancel the currently running Spell from the bare sidebar.
    CancelRunning,
    /// Refuse `q`, naming the running Spell and the `esc` remedy.
    RefuseQuit(SpellRefusal),
    /// Universal `ctrl+c` shutdown.
    Quit,
    /// An unmodified digit `1`–`9`: a Spell initiation by key (ADR-0058). The shell scans afresh and
    /// resolves it; the UI changes nothing but the Spellbook's mode.
    CastKey {
        /// The digit pressed.
        key: SpellKey,
    },
    /// `0` or a modified digit: cast nothing and say so (N4, N5).
    DigitFeedback(DigitFeedback),
}

/// Result of the shell's reserve/spawn attempt, used to settle the overlay without conflating a
/// no-child refusal with a spawned login shell that never crossed its boundaries.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CastSettlement<'a> {
    /// The operating system created a child; enter transcript mode immediately.
    Spawned {
        /// Safe identity of the newly committed run.
        name: &'a SpellName,
        /// Newly committed run-owned transcript.
        transcript: &'a Transcript,
    },
    /// No child exists; remain on the selected list row and show this refusal.
    Refused(SpellRefusal),
}

/// Applies the spawn commit point to the current overlay mode.
pub fn settle_cast(state: &mut SpellbookState, settlement: CastSettlement<'_>, body_height: usize) {
    match settlement {
        CastSettlement::Spawned { name, transcript } => {
            state.outcome = None;
            state.summary.clear();
            state.show_transcript(name, transcript, body_height);
        }
        CastSettlement::Refused(refusal) => {
            if matches!(
                state.mode,
                SpellbookMode::Input { .. } | SpellbookMode::CheckingKey { .. }
            ) {
                state.mode = SpellbookMode::List;
            }
            drop(refusal);
        }
    }
}

/// Key help drawn inside transcript mode.
#[must_use]
pub const fn spellbook_key_help() -> &'static str {
    "j/k or up/down scroll  esc back"
}

/// Handles one key with explicit overlay/running context, including layered Escape semantics.
#[must_use]
#[expect(
    clippy::too_many_lines,
    reason = "one arm per Spellbook mode, listed beside each other"
)]
pub fn handle_spellbook_key(
    state: Option<&mut SpellbookState>,
    key: KeyEvent,
    running: Option<&SpellName>,
    transcript_lines: usize,
    body_height: usize,
) -> SpellbookAction {
    if key.code == KeyCode::Char('c') && key.modifiers.contains(KeyModifiers::CONTROL) {
        return SpellbookAction::Quit;
    }
    let bare = key.modifiers.is_empty();
    let Some(state) = state else {
        return match key.code {
            KeyCode::Char('S') if key.modifiers.difference(KeyModifiers::SHIFT).is_empty() => {
                SpellbookAction::Open
            }
            KeyCode::Esc if bare && running.is_some() => SpellbookAction::CancelRunning,
            KeyCode::Char('q') if bare => running.map_or(SpellbookAction::Ignored, |running| {
                SpellbookAction::RefuseQuit(SpellRefusal::QuitWhileRunning {
                    running: running.clone(),
                })
            }),
            _ => SpellbookAction::Ignored,
        };
    };
    if matches!(state.mode, SpellbookMode::Input { .. }) {
        return handle_input_key(state, key);
    }
    if matches!(state.mode, SpellbookMode::Answering(_)) {
        let SpellbookMode::Answering(mut answering) =
            std::mem::replace(&mut state.mode, SpellbookMode::List)
        else {
            return SpellbookAction::Ignored;
        };
        let action = form::handle_form_key(state, &mut answering, key);
        state.mode = SpellbookMode::Answering(answering);
        return action;
    }
    if matches!(state.mode, SpellbookMode::List)
        && let KeyCode::Char(ch) = key.code
        && let Some(press) = digit_press(ch, key.modifiers)
    {
        return match press {
            DigitPress::Cast(key) => {
                state.mode = SpellbookMode::CheckingKey { key };
                SpellbookAction::CastKey { key }
            }
            DigitPress::Feedback(feedback) => SpellbookAction::DigitFeedback(feedback),
        };
    }
    if !bare {
        return SpellbookAction::Ignored;
    }
    match &state.mode {
        SpellbookMode::List => match key.code {
            KeyCode::Esc => SpellbookAction::Close,
            KeyCode::Up | KeyCode::Char('k') => {
                state.displaced = None;
                state.selected = state.selected.saturating_sub(1);
                SpellbookAction::Handled
            }
            KeyCode::Down | KeyCode::Char('j') => {
                state.displaced = None;
                state.selected = state
                    .selected
                    .saturating_add(1)
                    .min(state.rows.len().saturating_sub(1));
                SpellbookAction::Handled
            }
            KeyCode::Enter => match state.rows.get(state.selected) {
                Some(SpellbookRow::Summon) => state
                    .summon_folder
                    .clone()
                    .map_or(SpellbookAction::SummonUnavailable, SpellbookAction::Summon),
                Some(SpellbookRow::Spell(entry)) if entry.castable => match &entry.header {
                    SpellHeader::NoInput => SpellbookAction::Cast {
                        spell: entry.id.clone(),
                        input: None,
                    },
                    SpellHeader::Input(label) => {
                        let (spell, label) = (entry.id.clone(), label.clone());
                        state.mode = SpellbookMode::Input {
                            spell,
                            label,
                            line: String::new(),
                            note: None,
                        };
                        SpellbookAction::Handled
                    }
                    SpellHeader::File => SpellbookAction::Begin {
                        spell: entry.id.clone(),
                    },
                },
                Some(SpellbookRow::Spell(entry)) => entry
                    .refusal
                    .clone()
                    .map_or(SpellbookAction::Ignored, SpellbookAction::Refuse),
                None => SpellbookAction::Ignored,
            },
            _ => SpellbookAction::Ignored,
        },
        SpellbookMode::Transcript => match key.code {
            KeyCode::Esc => {
                state.mode = SpellbookMode::List;
                SpellbookAction::Handled
            }
            KeyCode::Up | KeyCode::Char('k') => {
                let newest = newest_for(
                    state,
                    transcript_lines,
                    body_height,
                    usize::from(state.width),
                );
                state.scroll = state.scroll.min(newest).saturating_sub(1);
                SpellbookAction::Handled
            }
            KeyCode::Down | KeyCode::Char('j') => {
                let newest = newest_for(
                    state,
                    transcript_lines,
                    body_height,
                    usize::from(state.width),
                );
                state.scroll = state.scroll.saturating_add(1).min(newest);
                SpellbookAction::Handled
            }
            _ => SpellbookAction::Ignored,
        },
        SpellbookMode::Checking { .. } | SpellbookMode::CheckingKey { .. } => match key.code {
            KeyCode::Esc => SpellbookAction::CancelCast,
            _ => SpellbookAction::Ignored,
        },
        SpellbookMode::Refused { .. } => match key.code {
            KeyCode::Esc => {
                state.mode = SpellbookMode::List;
                SpellbookAction::Handled
            }
            _ => SpellbookAction::Ignored,
        },
        // Handled above, before the modifier gate.
        SpellbookMode::Input { .. } | SpellbookMode::Answering(_) => SpellbookAction::Ignored,
    }
}

pub(crate) fn newest_scroll(
    lines: usize,
    has_drop_marker: bool,
    has_incomplete_marker: bool,
    body_height: usize,
) -> usize {
    let marker_height = usize::from(has_drop_marker) + usize::from(has_incomplete_marker);
    lines.saturating_sub(body_height.saturating_sub(marker_height).max(1))
}

/// Draws the Spellbook list or transcript into the complete supplied sidebar area.
pub fn draw_spellbook(
    buffer: &mut Buffer,
    area: Rect,
    state: &SpellbookState,
    words: Words,
    design: &Design,
) {
    if area.width == 0 || area.height == 0 {
        return;
    }
    let title = match &state.mode {
        SpellbookMode::List | SpellbookMode::CheckingKey { .. } => Term::Spellbook.display(words),
        SpellbookMode::Transcript => state
            .transcript_name
            .as_ref()
            .map_or_else(|| Term::Spellbook.display(words), |name| name.as_str()),
        SpellbookMode::Input { spell, .. } => state
            .rows
            .iter()
            .find_map(|row| match row {
                SpellbookRow::Spell(entry) if &entry.id == spell => Some(entry.name.as_str()),
                SpellbookRow::Spell(_) | SpellbookRow::Summon => None,
            })
            .unwrap_or_else(|| Term::Spellbook.display(words)),
        SpellbookMode::Answering(form) => form.title.as_str(),
        SpellbookMode::Checking { spell, .. } | SpellbookMode::Refused { spell, .. } => state
            .rows
            .iter()
            .find_map(|row| match row {
                SpellbookRow::Spell(entry) if &entry.id == spell => Some(entry.name.as_str()),
                SpellbookRow::Spell(_) | SpellbookRow::Summon => None,
            })
            .unwrap_or_else(|| Term::Spellbook.display(words)),
    };
    let title = InertText::from_untrusted(title);
    let title = title.as_str();
    let keys = match &state.mode {
        // The full row is 44 cells; a narrower overlay keeps the words that matter (ADR-0057).
        SpellbookMode::List if area.width < 44 => "j/k move  enter choose  esc close",
        SpellbookMode::List => "j/k or up/down move  enter choose  esc close",
        SpellbookMode::Transcript => spellbook_key_help(),
        SpellbookMode::Input { .. } => match words {
            Words::Necromancer => "type the line  enter cast  esc back",
            Words::Plain => "type the line  enter send  esc back",
        },
        SpellbookMode::Answering(_)
        | SpellbookMode::Checking { .. }
        | SpellbookMode::CheckingKey { .. }
        | SpellbookMode::Refused { .. } => form::keys_for_mode(state, words).unwrap_or(""),
    };
    buffer.set_stringn(
        area.x,
        area.y,
        title,
        usize::from(area.width),
        Style::default(),
    );
    let (body, keys_row) = crate::render::overlay_layout(area);
    if let Some(y) = keys_row {
        buffer.set_stringn(area.x, y, keys, usize::from(area.width), Style::default());
    }
    match &state.mode {
        SpellbookMode::List => draw_list(buffer, body, state, words, design),
        SpellbookMode::Transcript => draw_transcript(buffer, body, state, design),
        SpellbookMode::Input {
            label, line, note, ..
        } => draw_input(buffer, body, label, line, note.as_deref(), design),
        SpellbookMode::Answering(_)
        | SpellbookMode::Checking { .. }
        | SpellbookMode::CheckingKey { .. }
        | SpellbookMode::Refused { .. } => form::draw_form_body(buffer, body, state, words, design),
    }
}

/// The Summon row plus the catalog's entries in the Spellbook's order, and the folder's refusal.
fn catalog_rows(catalog: &SpellCatalog) -> (Vec<SpellbookRow>, Option<SpellRefusal>) {
    let refusal = match catalog.folder() {
        FolderObservation::Unreadable(refusal) => Some(refusal),
        FolderObservation::Listed | FolderObservation::Absent => None,
    };
    let mut rows = vec![SpellbookRow::Summon];
    rows.extend(
        catalog
            .ordered()
            .iter()
            .filter_map(|id| catalog.entry(id).cloned())
            .map(SpellbookRow::Spell),
    );
    (rows, refusal)
}

/// One entry's row as the grammar draws it (ADR-0058): marker, digit, slot, then the name and its
/// bracketed annotation.
struct EntryRow {
    /// `"  "` castable, `"! "` not castable or refused.
    marker: &'static str,
    /// The key's digit, or a space.
    digit: char,
    /// The mark the slot draws; `None` for an executable or a refused entry.
    mark: Option<SpellMark>,
    /// The name and annotation, from cell 7.
    text: String,
    /// Whether the row is drawn dim (not castable).
    dim: bool,
}

/// What a Spell file's row says in its bracket (ADR-0058).
fn file_annotation(file: &CatalogFile, words: Words) -> (String, bool) {
    if let Some((key, others)) = file.claimed_twice() {
        let who = match others {
            [only] => only.clone(),
            many => format!("{} others", many.len()),
        };
        return (format!("[key {} also claimed by {who}]", key.digit()), true);
    }
    if file.fatal() {
        let count = file.findings.len();
        let problems = format!("{count} problem{}", if count == 1 { "" } else { "s" });
        return (
            match words {
                Words::Necromancer => format!("[cannot be cast: {problems}]"),
                Words::Plain => format!("[can't be sent: {problems}]"),
            },
            true,
        );
    }
    let mut parts: Vec<String> = Vec::new();
    if matches!(
        file.glyph,
        GlyphSlot::Fallback(agentlemancer_core::spell::catalog::FallbackWhy::Refused(_))
    ) {
        parts.push("glyph refused".to_owned());
    }
    if file.inputs > 0 {
        let noun = if file.inputs == 1 { "input" } else { "inputs" };
        parts.push(match words {
            Words::Necromancer => format!("takes {} {noun}", file.inputs),
            Words::Plain => format!("asks for {} {noun}", file.inputs),
        });
    }
    parts.push(
        match words {
            Words::Necromancer => "checked at cast",
            Words::Plain => "checked when sent",
        }
        .to_owned(),
    );
    (format!("[{}]", parts.join(", ")), false)
}

/// The shown name of a Spell row: the authored name when the catalog read it, else the entry's.
fn shown_name<'a>(state: &'a SpellbookState, entry: &'a SpellEntry) -> &'a str {
    state
        .file_of(&entry.id)
        .and_then(|file| file.name.as_ref())
        .map_or(entry.name.as_str(), SpellName::as_str)
}

fn entry_row(state: &SpellbookState, entry: &SpellEntry, shown: &[&str], words: Words) -> EntryRow {
    let name = shown_name(state, entry);
    if !entry.castable {
        let word = if matches!(entry.refusal, Some(SpellRefusal::BadHeader { .. })) {
            "[bad header]"
        } else {
            "[refused]"
        };
        return EntryRow {
            marker: "! ",
            digit: ' ',
            mark: None,
            text: format!("{name}  {word}"),
            dim: true,
        };
    }
    match &entry.header {
        SpellHeader::NoInput => EntryRow {
            marker: "  ",
            digit: ' ',
            mark: None,
            text: name.to_owned(),
            dim: false,
        },
        SpellHeader::Input(label) => EntryRow {
            marker: "  ",
            digit: ' ',
            mark: None,
            text: format!("{name}  [input: {}]", label.inert().as_str()),
            dim: false,
        },
        SpellHeader::File => {
            let same = shown.iter().filter(|other| **other == name).count() > 1;
            let named = if same {
                let file = state
                    .file_of(&entry.id)
                    .map_or_else(|| entry.name.as_str(), |file| file.file.as_str());
                format!("{name} ({file})")
            } else {
                name.to_owned()
            };
            match state.file_of(&entry.id) {
                Some(file) => {
                    let (annotation, refused) = file_annotation(file, words);
                    let fatal = refused;
                    EntryRow {
                        marker: if fatal { "! " } else { "  " },
                        digit: match file.claim {
                            KeyClaim::Claims { key, .. } => key.digit(),
                            KeyClaim::NoKey | KeyClaim::Invalid { .. } | KeyClaim::Unread => ' ',
                        },
                        mark: Some(file.mark()),
                        text: format!("{named}  {annotation}"),
                        dim: fatal,
                    }
                }
                None => EntryRow {
                    marker: "  ",
                    digit: ' ',
                    mark: Some(SpellMark {
                        key: None,
                        glyph: GlyphSlot::Fallback(
                            agentlemancer_core::spell::catalog::FallbackWhy::NoneSet,
                        ),
                    }),
                    text: format!(
                        "{named}  {}",
                        match words {
                            Words::Necromancer => "[checked at cast]",
                            Words::Plain => "[checked when sent]",
                        }
                    ),
                    dim: false,
                },
            }
        }
    }
}

/// The cells before the name: marker (2), digit, space, the slot (2), space.
const NAME_COLUMN: u16 = 7;

#[expect(
    clippy::too_many_lines,
    reason = "one row grammar, drawn cell group by cell group"
)]
pub(super) fn draw_list(
    buffer: &mut Buffer,
    area: Rect,
    state: &SpellbookState,
    words: Words,
    design: &Design,
) {
    if let Some(refusal) = &state.refusal {
        Paragraph::new(refusal.full_in(words))
            .style(Style::default().fg(design.theme().color(RoleName::RoleDanger)))
            .wrap(Wrap { trim: false })
            .render(area, buffer);
        return;
    }
    let glyphs = design.glyphs();
    let shown: Vec<&str> = state
        .rows
        .iter()
        .filter_map(|row| match row {
            SpellbookRow::Spell(entry) => Some(shown_name(state, entry)),
            SpellbookRow::Summon => None,
        })
        .collect();
    let visible = usize::from(area.height);
    let start = state
        .selected
        .saturating_add(1)
        .saturating_sub(visible)
        .min(state.rows.len().saturating_sub(visible));
    let reading = state.catalog.is_none() && state.reading;
    for (offset, row) in state.rows.iter().skip(start).take(visible).enumerate() {
        let index = start.saturating_add(offset);
        let Ok(offset) = u16::try_from(offset) else {
            break;
        };
        let y = area.y.saturating_add(offset);
        let selected = index == state.selected;
        let primary = design.theme().color(RoleName::TextPrimary);
        let (whole, entry, mut style) = match row {
            SpellbookRow::Summon => (
                Some(format!("+ {}  [built-in]", Term::Summon.display(words))),
                None,
                Style::default().fg(primary),
            ),
            SpellbookRow::Spell(entry) => {
                let drawn = entry_row(state, entry, &shown, words);
                let color = if drawn.dim {
                    RoleName::TextDim
                } else {
                    RoleName::TextSelected
                };
                (
                    None,
                    Some(drawn),
                    Style::default().fg(design.theme().color(color)),
                )
            }
        };
        if selected {
            style = style
                .bg(design.theme().color(RoleName::SurfaceSelection))
                .add_modifier(Modifier::BOLD);
            buffer.set_style(Rect::new(area.x, y, area.width, 1), style);
        }
        if let Some(whole) = whole {
            buffer.set_stringn(area.x, y, whole, usize::from(area.width), style);
        }
        if let Some(drawn) = entry {
            buffer.set_stringn(
                area.x,
                y,
                format!("{}{} ", drawn.marker, drawn.digit),
                usize::from(area.width),
                style,
            );
            if area.width > 4 {
                // The slot is written at its own x, two cells: a one-cell glyph's second cell is a
                // written space, so a redraw from a wide glyph leaves no stale half behind.
                let slot = glyphs.spell_slot(drawn.mark.as_ref());
                buffer.set_stringn(
                    area.x + 4,
                    y,
                    slot,
                    usize::from(area.width - 4).min(2),
                    style,
                );
            }
            if area.width > NAME_COLUMN {
                let room = area.width - NAME_COLUMN;
                let text = glyphs.tier_prose(&drawn.text);
                buffer.set_stringn(
                    area.x + NAME_COLUMN,
                    y,
                    crate::render::truncate_in(&text, room, glyphs),
                    usize::from(room),
                    style,
                );
            }
        }
        if reading && index == 0 {
            let note = format!("reading the {}s folder…", Term::Spell.display(words));
            let text = glyphs.tier_prose(&note);
            let next = y.saturating_add(1);
            if next < area.bottom() && area.width > 2 {
                buffer.set_stringn(
                    area.x + 2,
                    next,
                    crate::render::truncate_in(&text, area.width - 2, glyphs),
                    usize::from(area.width - 2),
                    Style::default().fg(design.theme().color(RoleName::TextDim)),
                );
            }
        }
    }
}

fn draw_transcript(buffer: &mut Buffer, area: Rect, state: &SpellbookState, design: &Design) {
    let Some(transcript) = &state.transcript else {
        return;
    };
    if is_account(state) {
        draw_account(buffer, area, state, transcript, design);
        return;
    }
    let mut y = area.y;
    let bottom = area.bottom();
    let visibly_incomplete = state
        .outcome
        .as_ref()
        .is_some_and(|outcome| outcome.output == OutputCompleteness::VisiblyIncomplete);
    let line_bottom = bottom.saturating_sub(u16::from(visibly_incomplete));
    if transcript.dropped_lines() != 0 && y < line_bottom {
        buffer.set_stringn(
            area.x,
            y,
            format!("{} earlier lines dropped", transcript.dropped_lines()),
            usize::from(area.width),
            Style::default().fg(design.theme().color(RoleName::TextDim)),
        );
        y = y.saturating_add(1);
    }
    let newest_without_incomplete = newest_scroll(
        transcript.lines().len() + state.summary.len(),
        transcript.dropped_lines() != 0,
        false,
        usize::from(area.height),
    );
    let scroll = if visibly_incomplete && state.scroll >= newest_without_incomplete {
        newest_scroll(
            transcript.lines().len() + state.summary.len(),
            transcript.dropped_lines() != 0,
            true,
            usize::from(area.height),
        )
    } else {
        state.scroll
    };
    for line in transcript.lines().iter().skip(scroll) {
        if y >= line_bottom {
            break;
        }
        let stream = match (line.attribution, line.stream) {
            (SpellAttribution::LoginShellDiagnostics, SpellStream::Stdout) => "shell stdout: ",
            (SpellAttribution::LoginShellDiagnostics, SpellStream::Stderr) => "shell stderr: ",
            (SpellAttribution::Spell, SpellStream::Stdout) => "stdout: ",
            (SpellAttribution::Spell, SpellStream::Stderr) => "stderr: ",
            (SpellAttribution::Step, SpellStream::Stdout | SpellStream::Stderr) => "",
        };
        let marker = if line.incomplete {
            " [truncated/incomplete]"
        } else {
            ""
        };
        buffer.set_stringn(
            area.x,
            y,
            format!("{stream}{}{marker}", line.text),
            usize::from(area.width),
            Style::default(),
        );
        y = y.saturating_add(1);
    }
    let summary_from = scroll.saturating_sub(transcript.lines().len());
    for line in state.summary.iter().skip(summary_from) {
        if y >= line_bottom {
            break;
        }
        buffer.set_stringn(
            area.x,
            y,
            InertText::from_untrusted(line).as_str(),
            usize::from(area.width),
            Style::default(),
        );
        y = y.saturating_add(1);
    }
    if visibly_incomplete && area.height != 0 {
        buffer.set_stringn(
            area.x,
            bottom.saturating_sub(1),
            "output incomplete",
            usize::from(area.width),
            Style::default().fg(design.theme().color(RoleName::RoleDanger)),
        );
    }
}

/// A Spell file's transcript as the rows it draws: agentlemancer's own lines (the Step lines and
/// the account) wrapped to `width`, a child's output one row a line.
pub(crate) fn account_rows(
    transcript: &Transcript,
    summary: &[String],
    width: usize,
) -> Vec<String> {
    let mut rows = Vec::new();
    for line in transcript.lines() {
        let stream = match (line.attribution, line.stream) {
            (SpellAttribution::LoginShellDiagnostics, SpellStream::Stdout) => "shell stdout: ",
            (SpellAttribution::LoginShellDiagnostics, SpellStream::Stderr) => "shell stderr: ",
            (SpellAttribution::Spell, SpellStream::Stdout) => "stdout: ",
            (SpellAttribution::Spell, SpellStream::Stderr) => "stderr: ",
            (SpellAttribution::Step, SpellStream::Stdout | SpellStream::Stderr) => "",
        };
        let marker = if line.incomplete {
            " [truncated/incomplete]"
        } else {
            ""
        };
        let text = format!("{stream}{}{marker}", line.text);
        if line.attribution == SpellAttribution::Step {
            rows.extend(form::wrap(&text, width));
        } else {
            rows.push(text);
        }
    }
    for line in summary {
        rows.extend(form::wrap(InertText::from_untrusted(line).as_str(), width));
    }
    rows
}

/// Whether transcript mode draws a Spell file's account (wrapped rows) rather than a child's
/// output (one row a line).
pub(crate) fn is_account(state: &SpellbookState) -> bool {
    !state.summary.is_empty()
        || state.transcript.as_ref().is_some_and(|transcript| {
            transcript
                .lines()
                .iter()
                .any(|line| line.attribution == SpellAttribution::Step)
        })
}

/// The scroll position that pins the newest content for a `body_height`-row body `width` cells
/// wide: a row offset for a Spell file's account, a line index for a child's output (`lines`
/// counts the transcript's lines there).
pub(crate) fn newest_for(
    state: &SpellbookState,
    lines: usize,
    body_height: usize,
    width: usize,
) -> usize {
    let dropped = state
        .transcript
        .as_ref()
        .is_some_and(|transcript| transcript.dropped_lines() != 0);
    if let Some(transcript) = &state.transcript
        && is_account(state)
    {
        let rows = account_rows(transcript, &state.summary, width).len();
        return rows.saturating_sub(body_height.saturating_sub(usize::from(dropped)).max(1));
    }
    newest_scroll(
        lines + state.summary.len(),
        dropped,
        state
            .outcome
            .as_ref()
            .is_some_and(|outcome| outcome.output == OutputCompleteness::VisiblyIncomplete),
        body_height,
    )
}

/// A Spell file's transcript: agentlemancer's own lines (the Step lines and the account) wrap onto
/// as many rows as they need — a located finding must read whole — and a child's output keeps one
/// row a line. `scroll` is a row offset; pinned newest, the window starts at the row from which
/// everything after it fits, so a wrapped entry taller than the viewport is still reached.
fn draw_account(
    buffer: &mut Buffer,
    area: Rect,
    state: &SpellbookState,
    transcript: &Transcript,
    design: &Design,
) {
    let width = usize::from(area.width);
    let mut y = area.y;
    let bottom = area.bottom();
    if transcript.dropped_lines() != 0 && y < bottom {
        buffer.set_stringn(
            area.x,
            y,
            format!("{} earlier lines dropped", transcript.dropped_lines()),
            width,
            Style::default().fg(design.theme().color(RoleName::TextDim)),
        );
        y = y.saturating_add(1);
    }
    let rows = account_rows(transcript, &state.summary, width);
    let available = usize::from(bottom.saturating_sub(y));
    // The scroll is a row offset: a wrapped entry taller than the viewport is reached row by
    // row, never skipped whole. At or past the last window the transcript is pinned newest.
    let start = state
        .scroll
        .min(rows.len().saturating_sub(available.max(1)));
    for row in rows.iter().skip(start).take(available) {
        buffer.set_stringn(area.x, y, row, width, Style::default());
        y = y.saturating_add(1);
    }
}

/// Draws only the safe running name or typed outcome prose, never captured output.
pub fn draw_spell_footer(
    buffer: &mut Buffer,
    area: Rect,
    running: Option<&SpellName>,
    completed: Option<(&SpellName, &SpellOutcome)>,
    words: Words,
) {
    if area.width == 0 || area.height == 0 {
        return;
    }
    let footer = if let Some(name) = running {
        SpellFooter::Running(name.clone())
    } else if let Some((name, outcome)) = completed {
        SpellFooter::Completed {
            name: name.clone(),
            outcome: outcome.clone(),
        }
    } else {
        SpellFooter::None
    };
    if let Some(message) = spell_footer_message(&footer, words) {
        buffer.set_stringn(
            area.x,
            area.y,
            message.full,
            usize::from(area.width),
            Style::default(),
        );
    }
}

/// Handles one key in the input field: characters type, `backspace` erases, `esc` goes back to
/// the list (casting nothing), `enter` casts with the validated line or says why it cannot.
fn handle_input_key(state: &mut SpellbookState, key: KeyEvent) -> SpellbookAction {
    let SpellbookMode::Input {
        spell, line, note, ..
    } = &mut state.mode
    else {
        return SpellbookAction::Ignored;
    };
    if key
        .modifiers
        .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT)
    {
        return SpellbookAction::Ignored;
    }
    match key.code {
        KeyCode::Char('\0') => SpellbookAction::Ignored,
        KeyCode::Char(ch) => {
            if line.chars().count() >= INPUT_MAX_CHARS {
                *note = Some(INPUT_TOO_LONG.to_owned());
            } else {
                line.push(ch);
                *note = None;
            }
            SpellbookAction::Handled
        }
        KeyCode::Backspace => {
            line.pop();
            *note = None;
            SpellbookAction::Handled
        }
        KeyCode::Esc => {
            state.mode = SpellbookMode::List;
            SpellbookAction::Handled
        }
        KeyCode::Enter => match SpellInput::new(line.clone()) {
            Ok(input) => SpellbookAction::Cast {
                spell: spell.clone(),
                input: Some(input),
            },
            Err(problem) => {
                *note = Some(
                    match problem {
                        InputProblem::Empty => INPUT_EMPTY,
                        InputProblem::TooLong | InputProblem::Nul => INPUT_TOO_LONG,
                    }
                    .to_owned(),
                );
                SpellbookAction::Handled
            }
        },
        _ => SpellbookAction::Ignored,
    }
}

/// `enter` on an empty line (words I1).
const INPUT_EMPTY: &str = "type a line first — esc goes back";
/// A line over the bound, or holding a NUL (words I2).
const INPUT_TOO_LONG: &str = "at most 1024 characters";

/// Draws the field: the Spell's label, the line typed so far and the last note, each foreign
/// value through the inert boundary.
fn draw_input(
    buffer: &mut Buffer,
    area: Rect,
    label: &SpellLabel,
    line: &str,
    note: Option<&str>,
    design: &Design,
) {
    let width = usize::from(area.width);
    let rows = [
        Some((label.inert().as_str().to_owned(), Style::default())),
        Some((
            format!("> {}", InertText::from_untrusted(line).as_str()),
            Style::default().fg(design.theme().color(RoleName::TextSelected)),
        )),
        note.map(|note| {
            (
                note.to_owned(),
                Style::default().fg(design.theme().color(RoleName::RoleDanger)),
            )
        }),
    ];
    for (offset, row) in rows.into_iter().enumerate() {
        let Some((text, style)) = row else {
            continue;
        };
        let Ok(offset) = u16::try_from(offset) else {
            break;
        };
        if offset >= area.height {
            break;
        }
        buffer.set_stringn(area.x, area.y.saturating_add(offset), text, width, style);
    }
}

#[cfg(test)]
mod input_tests {
    use super::*;
    use agentlemancer_core::spell::{SpellContext, SpellId, SpellbookSnapshot};
    use std::path::PathBuf;

    fn entry(name: &str, header: SpellHeader) -> SpellEntry {
        let id = SpellId::new(PathBuf::from("/spells").join(name));
        SpellEntry {
            id,
            name: SpellName::from_file_name(name.as_ref(), Words::Necromancer),
            castable: true,
            refusal: None,
            header,
        }
    }

    fn label(text: &str) -> SpellHeader {
        // A label as the header parser mints it, so the test reads through the real path.
        let line = format!("# agentlemancer: input \"{text}\"\n");
        let reading = agentlemancer_core::spell::HeaderReading::Bytes {
            bytes: line.into_bytes(),
            whole: true,
        };
        match agentlemancer_core::spell::read_header(&reading) {
            Ok(header) => header,
            Err(problem) => panic!("a valid header: {problem:?}"),
        }
    }

    fn state(entries: Vec<SpellEntry>) -> SpellbookState {
        SpellbookState::from_snapshot(
            SpellbookSnapshot::Present {
                folder: agentlemancer_core::spell::SpellFolder::from_untrusted(
                    std::path::Path::new("/spells"),
                ),
                entries,
            },
            SpellContext::default(),
            None,
        )
    }

    fn press(state: &mut SpellbookState, code: KeyCode) -> SpellbookAction {
        handle_spellbook_key(
            Some(state),
            KeyEvent::new(code, KeyModifiers::NONE),
            None,
            0,
            10,
        )
    }

    fn typed(state: &mut SpellbookState, text: &str) {
        for ch in text.chars() {
            let action = handle_spellbook_key(
                Some(state),
                KeyEvent::new(KeyCode::Char(ch), KeyModifiers::SHIFT),
                None,
                0,
                10,
            );
            assert_eq!(action, SpellbookAction::Handled, "{ch:?}");
        }
    }

    /// The catalog of scan `generation` listing the Spell file `names` (key 1, 2, …), or no entry at all for an
    /// empty `names` — the folder listed with nothing in it, the shape a transient gap leaves.
    fn catalog_of(generation: u64, names: &[&str]) -> SpellCatalog {
        use agentlemancer_core::spell::catalog::{
            CatalogGeneration, FallbackWhy, GlyphSlot, KeyClaim, SpellKey,
        };
        let files: Vec<CatalogFile> = names
            .iter()
            .zip(1..)
            .map(|(name, digit)| CatalogFile {
                id: SpellId::new(PathBuf::from("/spells").join(name)),
                file: (*name).to_owned(),
                name: Some(SpellName::from_authored(name)),
                claim: KeyClaim::Claims {
                    key: SpellKey::new(digit).unwrap_or_else(|| panic!("a key")),
                    line: agentlemancer_core::spell::document::SourceLine::new(3),
                },
                glyph: GlyphSlot::Fallback(FallbackWhy::NoneSet),
                inputs: 0,
                findings: Vec::new(),
            })
            .collect();
        let entries = names
            .iter()
            .map(|name| entry(name, SpellHeader::File))
            .collect();
        SpellCatalog::assemble(
            CatalogGeneration::from_counter(generation),
            SpellbookSnapshot::Present {
                folder: agentlemancer_core::spell::SpellFolder::from_untrusted(
                    std::path::Path::new("/spells"),
                ),
                entries,
            },
            files,
        )
    }

    /// `enter` casts the row drawn as selected at the moment of the key: a refresh whose catalog lacks the
    /// selected Spell for a while moves the selection to Summon only while the Spell is gone, and the
    /// selection returns to it — by identity — when a later catalog lists it again.
    #[test]
    fn a_transient_catalog_gap_does_not_leave_the_selection_on_summon() {
        let mut state = SpellbookState::from_catalog(
            Some(&catalog_of(1, &["hold.toml"])),
            SpellContext::default(),
            None,
        );
        let hold = SpellId::new(PathBuf::from("/spells").join("hold.toml"));
        state.select_spell(&hold);
        assert_eq!(state.selected, 1, "Summon, hold");

        state.refresh(&catalog_of(2, &[]));
        assert_eq!(state.rows, vec![SpellbookRow::Summon]);
        assert_eq!(
            state.selected, 0,
            "the Spell is gone: Summon is drawn selected"
        );

        state.refresh(&catalog_of(3, &[]));
        assert_eq!(
            state.displaced.as_ref(),
            Some(&hold),
            "a longer gap remembers it"
        );

        state.refresh(&catalog_of(4, &["hold.toml"]));
        assert_eq!(state.selected, 1, "the Spell is back and selected again");
        assert_eq!(state.displaced, None);
        assert_eq!(
            press(&mut state, KeyCode::Enter),
            SpellbookAction::Begin { spell: hold },
            "enter casts the row selected before the gap, never Summon"
        );
    }

    /// A user's movement during a gap is the new choice: the Spell that returns is not selected over it.
    #[test]
    fn moving_during_a_gap_forgets_the_displaced_spell() {
        let mut state = SpellbookState::from_catalog(
            Some(&catalog_of(1, &["hold.toml"])),
            SpellContext::default(),
            None,
        );
        state.select_spell(&SpellId::new(PathBuf::from("/spells").join("hold.toml")));
        state.refresh(&catalog_of(2, &[]));
        let _ = press(&mut state, KeyCode::Down);
        assert_eq!(state.displaced, None);
        state.refresh(&catalog_of(3, &["hold.toml"]));
        assert_eq!(state.selected, 0, "the user chose Summon; it stays");
    }

    #[test]
    fn a_spell_without_the_header_casts_in_one_key() {
        let mut state = state(vec![entry("plain", SpellHeader::NoInput)]);
        state.selected = 1;
        let SpellbookAction::Cast { input, .. } = press(&mut state, KeyCode::Enter) else {
            panic!("enter casts");
        };
        assert_eq!(input, None);
        assert_eq!(state.mode, SpellbookMode::List);
    }

    #[test]
    fn an_input_spell_prompts_then_casts_with_the_typed_line_and_esc_casts_nothing() {
        let mut state = state(vec![entry("ticket", label("Ticket or URL"))]);
        state.selected = 1;
        assert_eq!(press(&mut state, KeyCode::Enter), SpellbookAction::Handled);
        assert!(matches!(state.mode, SpellbookMode::Input { .. }));
        typed(&mut state, "PROJ-12x");
        assert_eq!(
            press(&mut state, KeyCode::Backspace),
            SpellbookAction::Handled
        );
        let SpellbookAction::Cast { spell, input } = press(&mut state, KeyCode::Enter) else {
            panic!("enter casts the line");
        };
        assert_eq!(spell.as_path(), std::path::Path::new("/spells/ticket"));
        assert_eq!(input.as_ref().map(SpellInput::as_str), Some("PROJ-12"));

        // esc goes back to the list; nothing is cast, and the field is gone.
        let mut state = state_for_esc();
        assert_eq!(press(&mut state, KeyCode::Esc), SpellbookAction::Handled);
        assert_eq!(state.mode, SpellbookMode::List);
    }

    fn state_for_esc() -> SpellbookState {
        let mut state = state(vec![entry("ticket", label("Ticket"))]);
        state.selected = 1;
        let _ = press(&mut state, KeyCode::Enter);
        typed(&mut state, "abc");
        state
    }

    #[test]
    fn an_empty_line_does_not_cast_and_says_so() {
        let mut state = state_for_esc();
        for _ in 0..3 {
            let _ = press(&mut state, KeyCode::Backspace);
        }
        assert_eq!(press(&mut state, KeyCode::Enter), SpellbookAction::Handled);
        let SpellbookMode::Input { note, .. } = &state.mode else {
            panic!("the field stays open");
        };
        assert_eq!(note.as_deref(), Some("type a line first — esc goes back"));
    }

    #[test]
    fn control_and_alt_chords_and_nul_are_not_typed_and_the_line_has_a_bound() {
        let mut state = state_for_esc();
        for modifiers in [KeyModifiers::CONTROL, KeyModifiers::ALT] {
            let action = handle_spellbook_key(
                Some(&mut state),
                KeyEvent::new(KeyCode::Char('x'), modifiers),
                None,
                0,
                10,
            );
            assert_eq!(action, SpellbookAction::Ignored);
        }
        assert_eq!(
            handle_spellbook_key(
                Some(&mut state),
                KeyEvent::new(KeyCode::Char('\0'), KeyModifiers::NONE),
                None,
                0,
                10
            ),
            SpellbookAction::Ignored
        );
        let SpellbookMode::Input { line, .. } = &state.mode else {
            panic!("the field is open");
        };
        assert_eq!(line, "abc");
        typed(&mut state, &"z".repeat(INPUT_MAX_CHARS));
        let SpellbookMode::Input { line, note, .. } = &state.mode else {
            panic!("the field is open");
        };
        assert_eq!(line.chars().count(), INPUT_MAX_CHARS);
        assert_eq!(note.as_deref(), Some("at most 1024 characters"));
    }

    #[test]
    fn the_bound_counts_characters_not_bytes() {
        let mut state = state(vec![entry("ticket", label("Ticket"))]);
        state.selected = 1;
        assert_eq!(press(&mut state, KeyCode::Enter), SpellbookAction::Handled);
        typed(&mut state, &"é".repeat(INPUT_MAX_CHARS));
        let SpellbookAction::Cast { input, .. } = press(&mut state, KeyCode::Enter) else {
            panic!("enter casts the line");
        };
        assert_eq!(
            input.as_ref().map(|input| input.as_str().chars().count()),
            Some(INPUT_MAX_CHARS)
        );
    }

    #[test]
    fn the_label_and_the_typed_line_are_drawn_inert() {
        let mut state = state(vec![entry("odd", label("x\u{1b}[31my\u{202e}z"))]);
        state.selected = 1;
        let _ = press(&mut state, KeyCode::Enter);
        typed(&mut state, "a\u{202e}b");
        let area = Rect::new(0, 0, 60, 8);
        let mut buffer = Buffer::empty(area);
        draw_spellbook(
            &mut buffer,
            area,
            &state,
            Words::Necromancer,
            &Design::default(),
        );
        let text: String = (0..area.height)
            .flat_map(|y| {
                (0..area.width)
                    .map(move |x| (x, y))
                    .map(|(x, y)| buffer[(x, y)].symbol().to_owned())
                    .chain(std::iter::once("\n".to_owned()))
                    .collect::<Vec<_>>()
            })
            .collect();
        assert!(text.contains("x<U+001B>[31my<U+202E>z"), "{text}");
        assert!(text.contains("> a<U+202E>b"), "{text}");
        assert!(
            text.contains("type the line  enter cast  esc back"),
            "{text}"
        );
        assert!(!text.contains('\u{1b}') && !text.contains('\u{202e}'));
    }

    #[test]
    fn a_refused_cast_returns_the_field_to_the_list() {
        let mut state = state_for_esc();
        settle_cast(
            &mut state,
            CastSettlement::Refused(SpellRefusal::ChangedBeforeSpawn {
                spell: SpellId::new(PathBuf::from("/spells/ticket")),
                name: SpellName::from_file_name("ticket".as_ref(), Words::Necromancer),
            }),
            5,
        );
        assert_eq!(state.mode, SpellbookMode::List);
    }

    fn frame_text(state: &SpellbookState) -> String {
        let area = Rect::new(0, 0, 40, 24);
        let mut buffer = Buffer::empty(area);
        draw_spellbook(&mut buffer, area, state, Words::Plain, &Design::default());
        (0..area.height)
            .map(|y| {
                (0..area.width)
                    .map(|x| buffer[(x, y)].symbol())
                    .collect::<String>()
            })
            .collect::<Vec<_>>()
            .join("\n")
    }

    /// F-15: a wrapped finding taller than the viewport is reached row by row — scrolling is by
    /// rendered rows, so it never disappears behind the entries after it.
    #[test]
    fn a_wrapped_entry_taller_than_the_viewport_is_reached_row_by_row_and_the_end_pins() {
        let step = |text: String| agentlemancer_core::spell::TranscriptLine {
            stream: SpellStream::Stdout,
            attribution: SpellAttribution::Step,
            text,
            incomplete: false,
        };
        let mut transcript = Transcript::new(1);
        transcript.push(1, step(format!("finding {}", "word ".repeat(600))));
        transcript.push(1, step("the remedy line".to_owned()));
        let mut state = state(Vec::new());
        state.width = 40;
        state.show_transcript(
            &SpellName::from_file_name("x".as_ref(), Words::Necromancer),
            &transcript,
            20,
        );
        let pinned = frame_text(&state);
        assert!(pinned.contains("the remedy line"), "{pinned}");
        assert!(!pinned.contains("finding word"), "{pinned}");
        for _ in 0..400 {
            let up = KeyEvent::new(KeyCode::Up, KeyModifiers::NONE);
            let _ = handle_spellbook_key(Some(&mut state), up, None, 2, 20);
        }
        assert_eq!(state.scroll, 0);
        let top = frame_text(&state);
        assert!(top.contains("finding word"), "{top}");
        assert!(!top.contains("the remedy line"), "{top}");
        let mut middle = false;
        for _ in 0..30 {
            let down = KeyEvent::new(KeyCode::Down, KeyModifiers::NONE);
            let _ = handle_spellbook_key(Some(&mut state), down, None, 2, 20);
            middle |= !frame_text(&state).contains("finding word");
        }
        assert!(middle, "the long entry scrolls out row by row");
        for _ in 0..400 {
            let down = KeyEvent::new(KeyCode::Down, KeyModifiers::NONE);
            let _ = handle_spellbook_key(Some(&mut state), down, None, 2, 20);
        }
        assert_eq!(frame_text(&state), pinned, "the end pins again");
    }
}

#[cfg(test)]
mod key_tests {
    use super::*;
    use agentlemancer_core::spell::catalog::{FallbackWhy, GlyphCells, SpellGlyph};

    fn key(digit: i64) -> SpellKey {
        SpellKey::new(digit).unwrap_or_else(|| panic!("a key"))
    }

    #[test]
    fn zero_is_feedback_and_an_unmodified_digit_casts_with_or_without_shift() {
        assert_eq!(
            digit_press('0', KeyModifiers::NONE),
            Some(DigitPress::Feedback(DigitFeedback::Zero))
        );
        assert_eq!(
            digit_press('0', KeyModifiers::CONTROL),
            Some(DigitPress::Feedback(DigitFeedback::Zero))
        );
        assert_eq!(
            digit_press('5', KeyModifiers::NONE),
            Some(DigitPress::Cast(key(5)))
        );
        assert_eq!(
            digit_press('5', KeyModifiers::SHIFT),
            Some(DigitPress::Cast(key(5)))
        );
        assert_eq!(digit_press('x', KeyModifiers::NONE), None);
    }

    #[test]
    fn a_modified_digit_names_its_modifiers_in_order() {
        let Some(DigitPress::Feedback(feedback)) =
            digit_press('3', KeyModifiers::ALT | KeyModifiers::CONTROL)
        else {
            panic!("feedback");
        };
        assert_eq!(
            feedback.words(Words::Necromancer),
            "ctrl+alt+3 casts nothing — press 3 alone to cast the Spell with key 3"
        );
        assert_eq!(
            DigitFeedback::Zero.words(Words::Plain),
            "0 sends nothing — a script's key is 1-9"
        );
    }

    fn step(mark: SpellMark) -> SpellFooter {
        SpellFooter::Step {
            name: SpellName::from_authored("Build"),
            mark,
            at: 2,
            of: 3,
            kind: "run",
        }
    }

    #[test]
    fn the_footer_line_leads_with_the_slot_and_the_tier_prose() {
        let fire = SpellMark {
            key: Some(key(1)),
            glyph: GlyphSlot::Own(SpellGlyph::judged("🔥".to_owned(), GlyphCells::Two)),
        };
        let unicode = Glyphs::default();
        assert_eq!(
            spell_footer_line(&step(fire.clone()), Words::Necromancer, unicode, 60).as_deref(),
            Some("🔥 Spell 'Build' · step 2/3: run")
        );
        let ascii = Glyphs::new(
            crate::theme::GlyphTier::Ascii,
            crate::theme::PerState::Distinct,
        );
        assert_eq!(
            spell_footer_line(&step(fire), Words::Necromancer, ascii, 60).as_deref(),
            Some("1  Spell 'Build' - step 2/3: run")
        );
        let star = SpellMark {
            key: None,
            glyph: GlyphSlot::Fallback(FallbackWhy::NoneSet),
        };
        assert_eq!(
            spell_footer_line(&step(star), Words::Plain, unicode, 60).as_deref(),
            Some("✧  script 'Build' · step 2/3: run")
        );
    }

    #[test]
    fn a_state_before_the_file_is_read_draws_no_slot() {
        let checking = SpellFooter::Checking(SpellName::from_authored("key 1"));
        assert_eq!(
            spell_footer_line(&checking, Words::Necromancer, Glyphs::default(), 60).as_deref(),
            Some("Spell 'key 1' · checking")
        );
    }
}
