//! Protected acceptance contract for the keyboard-only Spellbook surface.

use std::path::PathBuf;

use agentlemancer_core::domain::{Crypt, CryptId, TickId, TrackingState};
use agentlemancer_core::lexicon::{Term, Words};
use agentlemancer_core::reconcile::Derived;
use agentlemancer_core::spell::*;
use agentlemancer_ui::theme::Design;
use agentlemancer_ui::*;
use ratatui::Terminal;
use ratatui::backend::TestBackend;
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;

fn key(code: KeyCode) -> KeyEvent {
    KeyEvent::new(code, KeyModifiers::NONE)
}

fn text(buffer: &Buffer) -> String {
    let area = buffer.area;
    (area.y..area.bottom())
        .map(|y| {
            (area.x..area.right())
                .map(|x| buffer[(x, y)].symbol())
                .collect::<String>()
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn row_cells(buffer: &Buffer, needle: &str) -> Vec<(String, ratatui::style::Style)> {
    let area = buffer.area;
    for y in area.y..area.bottom() {
        let row = (area.x..area.right())
            .map(|x| buffer[(x, y)].symbol())
            .collect::<String>();
        if let Some(byte) = row.find(needle) {
            let Ok(start) = u16::try_from(row[..byte].chars().count()) else {
                panic!("drawn row is wider than u16")
            };
            let Ok(width) = u16::try_from(needle.chars().count()) else {
                panic!("row label is wider than u16")
            };
            return (area.x..area.right())
                .map(|x| {
                    let cell = &buffer[(x, y)];
                    let symbol = if (area.x + start..area.x + start + width).contains(&x) {
                        "#".to_owned()
                    } else {
                        cell.symbol().to_owned()
                    };
                    (symbol, cell.style())
                })
                .collect();
        }
    }
    panic!("{needle:?} was not drawn")
}

fn row_containing(buffer: &Buffer, needle: &str) -> u16 {
    let area = buffer.area;
    (area.y..area.bottom())
        .find(|&y| {
            (area.x..area.right())
                .map(|x| buffer[(x, y)].symbol())
                .collect::<String>()
                .contains(needle)
        })
        .unwrap_or_else(|| panic!("{needle:?} was not drawn"))
}

fn mouse(kind: MouseEventKind, column: u16, row: u16) -> MouseEvent {
    MouseEvent {
        kind,
        column,
        row,
        modifiers: KeyModifiers::NONE,
    }
}

fn entry(raw: &str, castable: bool) -> SpellEntry {
    let name = SpellName::from_file_name(raw.as_ref(), Words::Necromancer);
    SpellEntry {
        id: SpellId::new(PathBuf::from("/tmp/spells").join(raw)),
        name: name.clone(),
        castable,
        refusal: (!castable).then(|| SpellRefusal::NotExecutable {
            spell: SpellId::new(PathBuf::from("/tmp/spells").join(raw)),
            name,
        }),
        header: SpellHeader::NoInput,
    }
}

fn present(entries: Vec<SpellEntry>) -> SpellbookState {
    SpellbookState::from_snapshot(
        SpellbookSnapshot::Present {
            folder: SpellFolder::from_untrusted(PathBuf::from("/tmp/spells").as_path()),
            entries,
        },
        SpellContext::default(),
        Some("/tmp/chamber".into()),
    )
}

fn rendered_row_cells(
    state: &SpellbookState,
    needle: &str,
) -> Vec<(String, ratatui::style::Style)> {
    let area = Rect::new(0, 0, 60, 10);
    let mut buffer = Buffer::empty(area);
    draw_spellbook(
        &mut buffer,
        area,
        state,
        Words::Necromancer,
        &Design::default(),
    );
    row_cells(&buffer, needle)
}

fn assert_row_kinds_are_visually_distinct(selected: bool) {
    let mut state = present(vec![
        entry("caster", true),
        entry("denied", false),
        entry("selection-anchor", true),
    ]);
    // Equal-width labels are normalized above, so only complete row treatment remains: styles,
    // modifiers, markers, glyphs, backgrounds, and every cell outside the varying name.
    let labels = ["Summon", "caster", "denied"];
    let rows = if selected {
        labels
            .iter()
            .enumerate()
            .map(|(index, label)| {
                state.selected = index;
                rendered_row_cells(&state, label)
            })
            .collect::<Vec<_>>()
    } else {
        state.selected = 3;
        labels
            .iter()
            .map(|label| rendered_row_cells(&state, label))
            .collect::<Vec<_>>()
    };
    assert_ne!(rows[0], rows[1], "Summon and a Spell look identical");
    assert_ne!(
        rows[0], rows[2],
        "Summon and a refused entry look identical"
    );
    assert_ne!(
        rows[1], rows[2],
        "a castable Spell and a refused entry look identical"
    );
}

fn transcript(lines: usize) -> Transcript {
    let mut transcript = Transcript::new(1);
    for number in 0..lines {
        transcript.push(
            1,
            TranscriptLine {
                stream: if number % 2 == 0 {
                    SpellStream::Stdout
                } else {
                    SpellStream::Stderr
                },
                attribution: SpellAttribution::Spell,
                text: format!("line-{number}"),
                incomplete: false,
            },
        );
    }
    transcript
}

fn spell_name(name: &str) -> SpellName {
    SpellName::from_file_name(name.as_ref(), Words::Plain)
}

#[test]
fn a1_non_executable_row_is_visible_distinct_and_enter_refuses_instead_of_casting() {
    let mut state = present(vec![entry("castable", true), entry("needs-mode", false)]);
    state.selected = 2;
    let action = handle_spellbook_key(Some(&mut state), key(KeyCode::Enter), None, 0, 8);
    let SpellbookAction::Refuse(refusal) = action else {
        panic!("non-executable row must not emit Cast")
    };
    assert!(refusal.full_in(Words::Necromancer).contains("needs-mode"));
    assert!(refusal.full_in(Words::Necromancer).contains("chmod +x"));
    let area = Rect::new(0, 0, 50, 8);
    let mut buffer = Buffer::empty(area);
    let design = Design::default();
    draw_spellbook(&mut buffer, area, &state, Words::Necromancer, &design);
    assert!(text(&buffer).contains("needs-mode"));
    assert_row_kinds_are_visually_distinct(false);
    assert_row_kinds_are_visually_distinct(true);
}

#[test]
fn a2_folder_refusal_is_drawn_instead_of_an_empty_spell_list() {
    let refusal = SpellRefusal::SpellbookUnreadable {
        folder: SpellFolder::from_untrusted(PathBuf::from("/tmp/spells").as_path()),
        detail: DiagnosticDetail::from_untrusted("permission denied"),
    };
    let state = SpellbookState::from_snapshot(
        SpellbookSnapshot::Refused(refusal),
        SpellContext::default(),
        None,
    );
    let area = Rect::new(0, 0, 60, 8);
    let mut buffer = Buffer::empty(area);
    draw_spellbook(&mut buffer, area, &state, Words::Plain, &Design::default());
    let drawn = text(&buffer);
    assert!(drawn.contains("permission denied"));
    assert!(!drawn.contains("no scripts"));
}

#[test]
fn a2_absent_folder_draws_a_normal_spellbook_with_summon_and_no_folder_refusal() {
    // OPERATOR EDIT (design_residue_ruling, run 4b26a80e). The design loop exhausted with
    // F20-A2-ABSENT-BROAD-NEGATIVE outstanding: the previous form of this test banned the
    // generic words "unavailable", "failed" and "error" anywhere in the whole frame. With
    // SpellContext::default() there is NO SELECTION, and D10 lets the built-in Summon row say
    // truthfully that it is unavailable — so that assertion failed CORRECT implementations.
    // A2 constrains the spells-directory refusal surface and nothing else. Judge this edit as
    // adversarially as anything the architect wrote; it was made by the operator, not earned
    // through review.
    fn render(snapshot: SpellbookSnapshot) -> String {
        let state = SpellbookState::from_snapshot(snapshot, SpellContext::default(), None);
        let area = Rect::new(0, 0, 60, 8);
        let mut buffer = Buffer::empty(area);
        draw_spellbook(&mut buffer, area, &state, Words::Plain, &Design::default());
        text(&buffer)
    }

    const DETAIL: &str = "sentinel-detail-9f3c";
    let folder = SpellFolder::from_untrusted(PathBuf::from("/tmp/absent-spells").as_path());

    let absent = render(SpellbookSnapshot::Absent {
        folder: folder.clone(),
    });
    let refused = render(SpellbookSnapshot::Refused(
        SpellRefusal::SpellbookUnreadable {
            folder: folder.clone(),
            detail: DiagnosticDetail::from_untrusted(DETAIL),
        },
    ));

    // Derived from the lexicon, never spelled literally: this test renders Words::Plain, where
    // Term::Summon is "Start" and Term::Spellbook is "Scripts". The operator's first version of
    // this test asserted the literal "Summon" here — inherited unexamined from the pre-rewrite
    // form, where it was invisible because draw_spellbook was still a todo!() stub. It surfaced
    // the moment the UI was implemented, and demanding it would have forced the builder to
    // restore exactly the hard-coded label F32-SUMMON-LEXICON-BYPASS rejects.
    for label in [
        Term::Spellbook.display(Words::Plain),
        Term::Summon.display(Words::Plain),
    ] {
        assert!(
            absent.contains(label),
            "the absent Spellbook must draw its plain-vocabulary label {label:?}: {absent:?}"
        );
    }

    // The Refused frame is the control. It proves this fixture can see a folder refusal at all,
    // so the absent frame's silence below is a fact about the snapshot and not about the render
    // size or the fixture — a negative with no control is the vacuous kind.
    assert!(
        refused.contains(DETAIL),
        "the Refused control must render its own detail: {refused:?}"
    );

    assert!(
        !absent.contains(DETAIL),
        "an absent folder must not render a refusal detail: {absent:?}"
    );
    // Both Form arms of `spellbook_unreadable`, so the assertion holds at any width.
    for refusal_prose in ["could not be read", "unreadable"] {
        assert!(
            !absent.to_lowercase().contains(refusal_prose),
            "an absent folder is a normal empty user-script list, not a refusal: {absent:?}"
        );
    }
}
#[test]
fn a45_hostile_diagnostics_are_safe_in_spellbook_refusal_and_footer_outcome() {
    let hostile = "denied \u{1b}]0;owned\u{7} \u{202e} detail";
    let hostile_folder = PathBuf::from("/tmp/folder\u{1b}]0;folder-owned\u{7}\u{202e}/spells");
    let detail = DiagnosticDetail::from_untrusted(hostile);
    let state = SpellbookState::from_snapshot(
        SpellbookSnapshot::Refused(SpellRefusal::SpellbookUnreadable {
            folder: SpellFolder::from_untrusted(&hostile_folder),
            detail: detail.clone(),
        }),
        SpellContext::default(),
        None,
    );
    let area = Rect::new(0, 0, 100, 8);
    let mut spellbook = Buffer::empty(area);
    draw_spellbook(
        &mut spellbook,
        area,
        &state,
        Words::Plain,
        &Design::default(),
    );
    let spellbook_text = text(&spellbook);
    assert!(spellbook_text.contains("owned"));
    assert!(spellbook_text.contains("folder-owned"));
    assert!(!spellbook_text.contains(['\u{1b}', '\u{7}', '\u{202e}']));

    let derived = Derived {
        tick: TickId::new(1),
        crypts: vec![],
        cards: vec![],
        hidden_crypts: Vec::new(),
    };
    let tracking = TrackingState::default();
    let catalog = CatalogView::unloaded();
    let notices = Notices::none();
    let view = UiView {
        derived: &derived,
        tracking: &tracking,
        catalog: &catalog,
        notices: &notices,
        panes: &[],
        own_pane: None,
        occupants: &[],
        since: &StateSince::default(),
        now: None,
        cockpit: &CockpitFacts::EMPTY,
    };
    let name = spell_name("failed-run");
    let mut ui = UiState::new();
    ui.report_spell_refusal(SpellRefusal::SpawnFailed {
        spell: SpellId::new("/tmp/spells/failed-run".into()),
        name: name.clone(),
        detail: detail.clone(),
    });
    let mut terminal = Terminal::new(TestBackend::new(100, 8))
        .unwrap_or_else(|error| panic!("could not build test terminal: {error}"));
    terminal
        .draw(|frame| draw(frame, &view, &ui))
        .unwrap_or_else(|error| panic!("draw failed: {error}"));
    let refusal_footer = text(terminal.backend().buffer());
    assert!(refusal_footer.contains("owned"));
    assert!(!refusal_footer.contains(['\u{1b}', '\u{7}', '\u{202e}']));

    let outcome = SpellOutcome {
        terminal: TerminalCause::ProcessFailure {
            operation: "wait".into(),
            detail,
        },
        startup: StartupClassification::Started,
        output: OutputCompleteness::Complete,
    };
    let footer_area = Rect::new(0, 0, 100, 2);
    let mut footer = Buffer::empty(footer_area);
    draw_spell_footer(
        &mut footer,
        footer_area,
        None,
        Some((&name, &outcome)),
        Words::Plain,
    );
    let footer_text = text(&footer);
    assert!(footer_text.contains("owned"));
    assert!(!footer_text.contains(['\u{1b}', '\u{7}', '\u{202e}']));
}

#[test]
fn a2_uninspectable_entry_is_its_own_drawn_non_castable_row() {
    let name = SpellName::from_file_name("broken-link".as_ref(), Words::Plain);
    let entry = SpellEntry {
        id: SpellId::new("/tmp/spells/broken-link".into()),
        name: name.clone(),
        castable: false,
        refusal: Some(SpellRefusal::EntryUninspectable {
            spell: SpellId::new("/tmp/spells/broken-link".into()),
            name,
        }),
        header: SpellHeader::NoInput,
    };
    let state = present(vec![entry]);
    let area = Rect::new(0, 0, 50, 8);
    let mut buffer = Buffer::empty(area);
    draw_spellbook(&mut buffer, area, &state, Words::Plain, &Design::default());
    assert!(text(&buffer).contains("broken-link"));
    assert!(matches!(state.rows[1], SpellbookRow::Spell(ref row) if !row.castable));
}

#[test]
fn a33_colliding_labels_remain_two_rows_and_keyboard_selection_reaches_each_identity() {
    let stripped = entry("\u{1b}", true);
    let literal = entry("(unnameable Spell)", true);
    assert_eq!(stripped.name, literal.name);
    assert_ne!(stripped.id, literal.id);
    let mut state = present(vec![stripped.clone(), literal.clone()]);
    assert_eq!(state.rows.len(), 3);
    let _ = handle_spellbook_key(Some(&mut state), key(KeyCode::Down), None, 0, 8);
    assert_eq!(state.selected, 1);
    assert!(
        matches!(&state.rows[state.selected], SpellbookRow::Spell(row) if row.id == stripped.id)
    );
    let _ = handle_spellbook_key(Some(&mut state), key(KeyCode::Down), None, 0, 8);
    assert_eq!(state.selected, 2);
    assert!(
        matches!(&state.rows[state.selected], SpellbookRow::Spell(row) if row.id == literal.id)
    );
}

#[test]
fn a10_summon_is_first_semantically_distinct_and_routes_to_existing_summon_action() {
    let mut state = present(vec![entry("build", true)]);
    assert!(matches!(state.rows[0], SpellbookRow::Summon));
    assert_eq!(
        handle_spellbook_key(Some(&mut state), key(KeyCode::Enter), None, 0, 8),
        SpellbookAction::Summon("/tmp/chamber".into())
    );
    let area = Rect::new(0, 0, 40, 8);
    let mut buffer = Buffer::empty(area);
    let design = Design::default();
    draw_spellbook(&mut buffer, area, &state, Words::Necromancer, &design);
    let drawn = text(&buffer);
    assert!(drawn.contains("Summon") && drawn.contains("build"));
}

#[test]
fn a10_spellbook_and_s_share_crypt_and_absent_selection_folder_decisions() {
    let crypt = CryptId::new(PathBuf::from("/tmp/selected-crypt"));
    let derived = Derived {
        tick: TickId::new(1),
        crypts: vec![Crypt {
            id: crypt.clone(),
            title: "selected-crypt".into(),
            cards: vec![],
            kind: agentlemancer_core::domain::CryptKind::Folder,
            hidden: false,
            chambers: Vec::new(),
        }],
        cards: vec![],
        hidden_crypts: Vec::new(),
    };
    let tracking = TrackingState::default();
    let catalog = CatalogView::unloaded();
    let notices = Notices::none();
    let view = UiView {
        derived: &derived,
        tracking: &tracking,
        catalog: &catalog,
        notices: &notices,
        panes: &[],
        own_pane: None,
        occupants: &[],
        since: &StateSince::default(),
        now: None,
        cockpit: &CockpitFacts::EMPTY,
    };

    let mut selected = UiState::new();
    selected.select(Selection::Crypt(crypt));
    let shared_folder = summon_folder_for_selection(&selected, &view);
    assert_eq!(shared_folder, Some(PathBuf::from("/tmp/selected-crypt")));
    assert_eq!(
        handle_key(key(KeyCode::Char('s')), &mut selected, &view),
        KeyOutcome::Handled
    );
    // A field-tolerant match (Arc 19 slice 3, `ADR-0044`): the overlay gains `landing`, which a
    // project header leaves `None` — pinned by the `enter` tests in `keys.rs`.
    assert!(
        matches!(
            selected.overlay(),
            Overlay::Summon {
                folder,
                harness: agentlemancer_core::domain::HarnessKind::ClaudeCode,
                ..
            } if folder.as_path() == std::path::Path::new("/tmp/selected-crypt")
        ),
        "{:?}",
        selected.overlay()
    );
    let mut spellbook = SpellbookState::from_snapshot(
        SpellbookSnapshot::Absent {
            folder: SpellFolder::from_untrusted(PathBuf::from("/tmp/spells").as_path()),
        },
        SpellContext::default(),
        shared_folder,
    );
    assert_eq!(
        handle_spellbook_key(Some(&mut spellbook), key(KeyCode::Enter), None, 0, 8),
        SpellbookAction::Summon(PathBuf::from("/tmp/selected-crypt"))
    );

    let mut absent = UiState::new();
    assert_eq!(summon_folder_for_selection(&absent, &view), None);
    assert_eq!(
        handle_key(key(KeyCode::Char('s')), &mut absent, &view),
        KeyOutcome::Handled
    );
    assert!(matches!(absent.overlay(), Overlay::None));
    let mut spellbook = SpellbookState::from_snapshot(
        SpellbookSnapshot::Absent {
            folder: SpellFolder::from_untrusted(PathBuf::from("/tmp/spells").as_path()),
        },
        SpellContext::default(),
        None,
    );
    assert_eq!(
        handle_spellbook_key(Some(&mut spellbook), key(KeyCode::Enter), None, 0, 8),
        SpellbookAction::SummonUnavailable
    );
}

#[test]
fn a11_uppercase_s_is_bound_documented_and_transcript_teaches_every_scroll_key() {
    assert_eq!(
        handle_spellbook_key(None, key(KeyCode::Char('S')), None, 0, 8),
        SpellbookAction::Open
    );
    assert!(KEY_HELP.iter().any(|help| help.keys == "S"));
    let derived = Derived {
        tick: TickId::new(1),
        crypts: vec![],
        cards: vec![],
        hidden_crypts: Vec::new(),
    };
    let tracking = TrackingState::default();
    let catalog = CatalogView::unloaded();
    let notices = Notices::none();
    let mut ui = UiState::new();
    assert_eq!(
        handle_key(
            key(KeyCode::Char('S')),
            &mut ui,
            &UiView {
                derived: &derived,
                tracking: &tracking,
                catalog: &catalog,
                notices: &notices,
                panes: &[],
                own_pane: None,
                occupants: &[],
                since: &StateSince::default(),
                now: None,
                cockpit: &CockpitFacts::EMPTY,
            },
        ),
        KeyOutcome::Spellbook(SpellbookAction::Open),
        "the shared input outcome, not a disconnected helper, must reach the shell"
    );
    let help = spellbook_key_help();
    for word in ["j", "k", "up", "down", "esc"] {
        assert!(help.contains(word), "missing {word}: {help}");
    }
}

#[test]
fn a12_footer_scrubs_hostile_filename_but_does_not_parse_away_harmless_payload() {
    let hostile =
        SpellName::from_file_name("name\u{1b}]0;owned\u{7}\u{202e}".as_ref(), Words::Plain);
    let area = Rect::new(0, 0, 60, 2);
    let mut buffer = Buffer::empty(area);
    draw_spell_footer(&mut buffer, area, Some(&hostile), None, Words::Plain);
    let drawn = text(&buffer);
    assert!(drawn.contains("name"));
    assert!(
        drawn.contains("owned"),
        "central scrub removes controls, not printable payload"
    );
    assert!(!drawn.contains(['\u{1b}', '\u{7}', '\u{202e}']));
    assert!(
        !drawn.contains("line-"),
        "the footer never previews transcript output"
    );
}

#[test]
fn a13_all_terminal_causes_are_drawn_without_collapsing_one_into_another() {
    let spell = SpellName::from_file_name("deploy".as_ref(), Words::Plain);
    for (terminal, expected) in [
        (TerminalCause::Exit(0), "done"),
        (TerminalCause::Exit(7), "7"),
        (TerminalCause::Signal(9), "signal"),
        (TerminalCause::Cancelled, "cancel"),
        (TerminalCause::Shutdown, "shut"),
    ] {
        let outcome = SpellOutcome {
            terminal,
            startup: StartupClassification::Started,
            output: OutputCompleteness::Complete,
        };
        let area = Rect::new(0, 0, 80, 2);
        let mut buffer = Buffer::empty(area);
        draw_spell_footer(
            &mut buffer,
            area,
            None,
            Some((&spell, &outcome)),
            Words::Plain,
        );
        assert!(text(&buffer).to_lowercase().contains(expected));
    }
}

#[test]
fn a16_spellbook_and_outcomes_render_in_necromancer_and_plain_vocabularies() {
    let state = present(vec![]);
    for (words, title_word) in [(Words::Necromancer, "Spellbook"), (Words::Plain, "Scripts")] {
        let area = Rect::new(0, 0, 60, 8);
        let mut buffer = Buffer::empty(area);
        draw_spellbook(&mut buffer, area, &state, words, &Design::default());
        assert!(text(&buffer).contains(title_word));
    }
}

#[test]
fn a26_spawn_enters_transcript_directly_and_no_child_refusal_stays_on_list() {
    let mut ui = UiState::new();
    ui.open_spellbook(present(vec![entry("build", true)]));
    let output = transcript(2);
    let name = spell_name("build");
    ui.settle_spellbook_cast(
        CastSettlement::Spawned {
            name: &name,
            transcript: &output,
        },
        4,
    );
    let Overlay::Spellbook(state) = ui.overlay() else {
        panic!("the shell-facing transition replaced the Spellbook")
    };
    assert_eq!(state.mode, SpellbookMode::Transcript);
    let completed = SpellOutcome {
        terminal: TerminalCause::Exit(0),
        startup: StartupClassification::Started,
        output: OutputCompleteness::Complete,
    };
    ui.refresh_spellbook_transcript(&name, &output, Some(&completed), 4);
    let Overlay::Spellbook(state) = ui.overlay() else {
        panic!("refreshing the projection replaced the Spellbook")
    };
    assert_eq!(state.outcome.as_ref(), Some(&completed));

    ui.close_overlay();
    let mut refused_state = present(vec![entry("build", true)]);
    refused_state.selected = 1;
    ui.open_spellbook(refused_state);
    ui.settle_spellbook_cast(
        CastSettlement::Refused(SpellRefusal::EntropyUnavailable {
            spell: SpellId::new("/tmp/spells/build".into()),
            name: SpellName::from_file_name("build".as_ref(), Words::Plain),
        }),
        4,
    );
    let Overlay::Spellbook(state) = ui.overlay() else {
        panic!("a no-child refusal closed the Spellbook")
    };
    assert_eq!(state.mode, SpellbookMode::List);
    assert_eq!(state.selected, 1);
}

#[test]
fn a26_transcript_title_names_the_running_and_reopened_completed_spell() {
    let name = spell_name("named-run");
    let output = transcript(2);
    let mut running = present(vec![entry("named-run", true)]);
    settle_cast(
        &mut running,
        CastSettlement::Spawned {
            name: &name,
            transcript: &output,
        },
        4,
    );

    let render = |state: &SpellbookState| {
        let area = Rect::new(0, 0, 60, 8);
        let mut buffer = Buffer::empty(area);
        draw_spellbook(&mut buffer, area, state, Words::Plain, &Design::default());
        text(&buffer)
    };
    let running_frame = render(&running);
    assert!(
        running_frame
            .lines()
            .next()
            .is_some_and(|line| line.contains("named-run")),
        "transcript title did not name the running Spell: {running_frame:?}"
    );

    let mut history = SpellHistory::new();
    let Ok(reservation) = history.reserve(name.clone()) else {
        panic!("first run did not reserve")
    };
    let committed = history.commit_spawn(reservation);
    history.completed(
        committed,
        SpellOutcome {
            terminal: TerminalCause::Exit(0),
            startup: StartupClassification::Started,
            output: OutputCompleteness::Complete,
        },
    );
    let Ok(refused) = history.reserve(spell_name("no-child")) else {
        panic!("completed run did not release the slot")
    };
    history.abort_spawn(refused);

    let mut reopened = present(vec![]);
    let Some(completed_name) = history.transcript_name() else {
        panic!("completed transcript lost its safe identity")
    };
    let Some(completed_transcript) = history.transcript() else {
        panic!("completed transcript did not survive a no-child refusal")
    };
    reopened.show_transcript(completed_name, completed_transcript, 4);
    reopened.outcome = history.outcome().cloned();
    let reopened_frame = render(&reopened);
    assert!(
        reopened_frame
            .lines()
            .next()
            .is_some_and(|line| line.contains("named-run")),
        "reopened transcript title lost the most recent completed Spell: {reopened_frame:?}"
    );
    assert!(
        !reopened_frame
            .lines()
            .next()
            .is_some_and(|line| line.contains("no-child"))
    );
}

#[test]
fn a30_transcript_opens_newest_draws_scrolled_older_line_and_clamps_both_ends() {
    let output = transcript(20);
    let mut state = present(vec![]);
    state.show_transcript(&spell_name("scroll-test"), &output, 4);
    let newest = state.scroll;
    assert!(newest > 0);
    for _ in 0..100 {
        let _ = handle_spellbook_key(Some(&mut state), key(KeyCode::Up), None, 20, 4);
    }
    assert_eq!(state.scroll, 0);
    let area = Rect::new(0, 0, 40, 8);
    let mut buffer = Buffer::empty(area);
    draw_spellbook(&mut buffer, area, &state, Words::Plain, &Design::default());
    assert!(text(&buffer).contains("line-0"));
    for _ in 0..100 {
        let _ = handle_spellbook_key(Some(&mut state), key(KeyCode::Char('j')), None, 20, 4);
    }
    assert_eq!(state.scroll, newest);
}

#[test]
fn a22_and_a34_line_truncation_head_drop_and_incomplete_drain_are_drawn_not_flags_only() {
    let mut output = Transcript::new(1);
    for number in 0..10_000 {
        output.push(
            1,
            TranscriptLine {
                stream: SpellStream::Stdout,
                attribution: SpellAttribution::Spell,
                text: format!("old-{number}-{}", "x".repeat(20)),
                incomplete: false,
            },
        );
    }
    output.push(
        1,
        TranscriptLine {
            stream: SpellStream::Stderr,
            attribution: SpellAttribution::Spell,
            text: "newest".into(),
            incomplete: true,
        },
    );
    let mut state = present(vec![]);
    state.show_transcript(&spell_name("retention-test"), &output, 20);
    let outcome = SpellOutcome {
        terminal: TerminalCause::Exit(7),
        startup: StartupClassification::Started,
        output: OutputCompleteness::VisiblyIncomplete,
    };
    state.outcome = Some(outcome);
    let area = Rect::new(0, 0, 80, 24);
    let mut buffer = Buffer::empty(area);
    draw_spellbook(&mut buffer, area, &state, Words::Plain, &Design::default());
    let drawn = text(&buffer).to_lowercase();
    assert!(drawn.contains(&format!("{} earlier lines dropped", output.dropped_lines())));
    assert!(drawn.contains("newest"));
    assert!(drawn.contains("truncated") || drawn.contains("incomplete"));
}

#[test]
fn a25_and_a35_render_marks_shell_stdout_and_stderr_without_drawing_the_boundary() {
    let mut output = Transcript::new(1);
    for (stream, attribution, text) in [
        (
            SpellStream::Stdout,
            SpellAttribution::LoginShellDiagnostics,
            "rc-warning",
        ),
        (
            SpellStream::Stdout,
            SpellAttribution::Spell,
            "ordinary-output",
        ),
        (
            SpellStream::Stderr,
            SpellAttribution::Spell,
            "ordinary-error",
        ),
    ] {
        output.push(
            1,
            TranscriptLine {
                stream,
                attribution,
                text: text.into(),
                incomplete: false,
            },
        );
    }
    let mut state = present(vec![]);
    state.show_transcript(&spell_name("attribution-test"), &output, 8);
    let area = Rect::new(0, 0, 80, 12);
    let mut buffer = Buffer::empty(area);
    draw_spellbook(&mut buffer, area, &state, Words::Plain, &Design::default());
    let drawn = text(&buffer).to_lowercase();
    let row_containing = |payload: &str| {
        drawn
            .lines()
            .find(|row| row.contains(payload))
            .unwrap_or_else(|| panic!("{payload:?} was not drawn"))
    };
    let diagnostic_row = row_containing("rc-warning");
    assert!(diagnostic_row.contains("shell stdout"));
    let output_row = row_containing("ordinary-output");
    assert!(output_row.contains("stdout") && !output_row.contains("shell stdout"));
    let error_row = row_containing("ordinary-error");
    assert!(error_row.contains("stderr") && !error_row.contains("shell stderr"));
    assert!(!drawn.contains("__agentlemancer_spell_boundary_"));
}

#[test]
fn a8_escape_layers_q_refuses_with_remedy_and_ctrl_c_remains_shutdown() {
    let running = SpellName::from_file_name("long-run".as_ref(), Words::Necromancer);
    let mut state = present(vec![]);
    state.mode = SpellbookMode::Transcript;
    assert_eq!(
        handle_spellbook_key(Some(&mut state), key(KeyCode::Esc), Some(&running), 0, 5),
        SpellbookAction::Handled
    );
    assert_eq!(state.mode, SpellbookMode::List);
    assert_eq!(
        handle_spellbook_key(Some(&mut state), key(KeyCode::Esc), Some(&running), 0, 5),
        SpellbookAction::Close
    );
    assert_eq!(
        handle_spellbook_key(None, key(KeyCode::Esc), Some(&running), 0, 5),
        SpellbookAction::CancelRunning
    );
    let SpellbookAction::RefuseQuit(refusal) =
        handle_spellbook_key(None, key(KeyCode::Char('q')), Some(&running), 0, 5)
    else {
        panic!()
    };
    let prose = refusal.full_in(Words::Necromancer);
    assert!(prose.contains("long-run") && prose.contains("esc"));
    assert_eq!(
        handle_spellbook_key(
            None,
            KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL),
            Some(&running),
            0,
            5
        ),
        SpellbookAction::Quit
    );
}

#[test]
fn a8_running_status_coexists_with_q_remedy_and_ordinary_footer_precedence() {
    let derived = Derived {
        tick: TickId::new(1),
        crypts: vec![],
        cards: vec![],
        hidden_crypts: Vec::new(),
    };
    let tracking = TrackingState::default();
    let catalog = CatalogView::unloaded();
    let notices = Notices::none();
    let view = UiView {
        derived: &derived,
        tracking: &tracking,
        catalog: &catalog,
        notices: &notices,
        panes: &[],
        own_pane: None,
        occupants: &[],
        since: &StateSince::default(),
        now: None,
        cockpit: &CockpitFacts::EMPTY,
    };
    let running = SpellName::from_file_name("long-run".as_ref(), Words::Necromancer);
    let mut ui = UiState::new();
    ui.set_spell_footer(SpellFooter::Running(running.clone()));
    ui.report_spell_refusal(SpellRefusal::QuitWhileRunning {
        running: running.clone(),
    });

    let render = |ui: &UiState| {
        let mut terminal = match Terminal::new(TestBackend::new(100, 8)) {
            Ok(terminal) => terminal,
            Err(error) => panic!("could not build a test terminal: {error}"),
        };
        if let Err(error) = terminal.draw(|frame| draw(frame, &view, ui)) {
            panic!("draw failed: {error}");
        }
        text(terminal.backend().buffer())
    };
    let refusal_frame = render(&ui);
    assert!(refusal_frame.contains("long-run"));
    assert!(refusal_frame.contains("esc"));

    ui.report(ActionOutcome::Unavailable {
        action: "higher-priority action".into(),
        reason: "ordinary footer survives".into(),
    });
    let ordinary_frame = render(&ui);
    assert!(ordinary_frame.contains("ordinary footer survives"));
    assert!(ordinary_frame.contains("long-run"));
}

#[test]
fn a42_at_ag_shaped_output_stays_ordinary_drawn_transcript_on_both_streams() {
    let mut output = Transcript::new(1);
    let mut expected = Vec::new();
    for stream in [SpellStream::Stdout, SpellStream::Stderr] {
        let mut decoder = StreamDecoder::new(stream, "private-boundary".into());
        let mut lines = decoder.push(
            b"private-boundary\n@gentle ask ticket\n@gentle notice build-ready\n@gentle summon /tmp/work\n",
        );
        if stream == SpellStream::Stderr {
            assert!(
                decoder.push(b"@gentle notice final-fragment").is_empty(),
                "expected an empty result"
            );
            lines.extend(decoder.finish());
        }
        for line in lines {
            assert_eq!(line.stream, stream);
            assert_eq!(line.attribution, SpellAttribution::Spell);
            expected.push(line.text.clone());
            output.push(1, line);
        }
    }
    assert!(
        output
            .lines()
            .iter()
            .any(|line| line.text == "@gentle notice final-fragment" && line.incomplete)
    );

    let mut state = present(vec![]);
    state.show_transcript(&spell_name("command-shaped-test"), &output, 12);
    assert!(
        state.outcome.is_none(),
        "output must not manufacture an outcome"
    );
    let area = Rect::new(0, 0, 100, 16);
    let mut buffer = Buffer::empty(area);
    draw_spellbook(&mut buffer, area, &state, Words::Plain, &Design::default());
    let drawn = text(&buffer);
    for ordinary_line in expected {
        assert!(
            drawn.contains(&ordinary_line),
            "command-shaped output was not drawn as ordinary transcript text: {ordinary_line:?}"
        );
    }
}

#[test]
fn a43_clicks_and_wheel_are_inert_on_every_spellbook_row_and_transcript_content() {
    let derived = Derived {
        tick: TickId::new(1),
        crypts: vec![],
        cards: vec![],
        hidden_crypts: Vec::new(),
    };
    let tracking = TrackingState::default();
    let catalog = CatalogView::unloaded();
    let notices = Notices::none();
    let view = UiView {
        derived: &derived,
        tracking: &tracking,
        catalog: &catalog,
        notices: &notices,
        panes: &[],
        own_pane: None,
        occupants: &[],
        since: &StateSince::default(),
        now: None,
        cockpit: &CockpitFacts::EMPTY,
    };
    let width = 60;
    let height = 12;
    let area = Rect::new(0, 0, width, height - 1);

    let list = present(vec![entry("castable", true), entry("needs-mode", false)]);
    let mut list_buffer = Buffer::empty(area);
    draw_spellbook(
        &mut list_buffer,
        area,
        &list,
        Words::Necromancer,
        &Design::default(),
    );
    for label in ["Summon", "castable", "needs-mode"] {
        let row = row_containing(&list_buffer, label);
        for kind in [
            MouseEventKind::Down(MouseButton::Left),
            MouseEventKind::Down(MouseButton::Right),
            MouseEventKind::ScrollUp,
            MouseEventKind::ScrollDown,
        ] {
            let mut ui = UiState::new();
            ui.open_spellbook(list.clone());
            let before = ui.clone();
            let outcome = handle_mouse(mouse(kind, 5, row), &mut ui, &view, width, height);
            assert_eq!(outcome, KeyOutcome::Ignored, "{label} {kind:?}");
            assert_eq!(ui, before, "{label} {kind:?} changed the Spellbook");
        }
    }

    let output = transcript(20);
    let mut transcript_state = present(vec![]);
    transcript_state.show_transcript(&spell_name("mouse-test"), &output, 6);
    let mut transcript_buffer = Buffer::empty(area);
    draw_spellbook(
        &mut transcript_buffer,
        area,
        &transcript_state,
        Words::Plain,
        &Design::default(),
    );
    let transcript_row = row_containing(&transcript_buffer, "line-19");
    for kind in [
        MouseEventKind::Down(MouseButton::Left),
        MouseEventKind::Down(MouseButton::Right),
        MouseEventKind::ScrollUp,
        MouseEventKind::ScrollDown,
    ] {
        let mut ui = UiState::new();
        ui.open_spellbook(transcript_state.clone());
        let before = ui.clone();
        let outcome = handle_mouse(
            mouse(kind, 5, transcript_row),
            &mut ui,
            &view,
            width,
            height,
        );
        assert_eq!(outcome, KeyOutcome::Ignored, "transcript {kind:?}");
        assert_eq!(ui, before, "transcript {kind:?} changed the Spellbook");
    }
}
