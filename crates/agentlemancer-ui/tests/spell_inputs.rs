//! Acceptance tests for the Spell file's input surface (ADR-0057): what a text field keeps raw,
//! where its bound sits, and that a choice needs an explicit `enter`.

use std::path::PathBuf;

use agentlemancer_core::spell::SpellbookSnapshot;
use agentlemancer_core::spell::{INPUT_MAX_CHARS, SpellContext, SpellFolder, SpellId};
use agentlemancer_ui::*;

fn key(code: KeyCode) -> KeyEvent {
    KeyEvent::new(code, KeyModifiers::NONE)
}

fn form_state(inputs: Vec<FormInput>) -> SpellbookState {
    let mut state = SpellbookState::from_snapshot(
        SpellbookSnapshot::Absent {
            folder: SpellFolder::from_untrusted(PathBuf::from("/tmp/spells").as_path()),
        },
        SpellContext::default(),
        None,
    );
    state.width = 92;
    state.viewport_height = 20;
    state.mode = SpellbookMode::Answering(Box::new(AnswerForm::new(
        SpellId::new(PathBuf::from("/tmp/spells/x.toml")),
        "X".to_owned(),
        "in proj".to_owned(),
        inputs,
    )));
    state
}

fn text_input(label: &str) -> FormInput {
    FormInput {
        label: label.to_owned(),
        kind: FormInputKind::Text,
    }
}

fn choices_input(label: &str, values: &[&str]) -> FormInput {
    FormInput {
        label: label.to_owned(),
        kind: FormInputKind::Choices(values.iter().map(|value| (*value).to_owned()).collect()),
    }
}

fn press(state: &mut SpellbookState, code: KeyCode) -> SpellbookAction {
    handle_spellbook_key(Some(state), key(code), None, 0, 8)
}

fn type_str(state: &mut SpellbookState, text: &str) {
    for ch in text.chars() {
        assert_eq!(
            press(state, KeyCode::Char(ch)),
            SpellbookAction::Handled,
            "{ch:?}"
        );
    }
}

fn form(state: &SpellbookState) -> &AnswerForm {
    let SpellbookMode::Answering(form) = &state.mode else {
        panic!("the form is open")
    };
    form
}

#[test]
fn s5_a_text_answer_keeps_its_leading_and_trailing_spaces_byte_for_byte() {
    let mut state = form_state(vec![text_input("Name")]);
    type_str(&mut state, "  a b\t ");
    let SpellbookAction::Answered { answers, .. } = press(&mut state, KeyCode::Enter) else {
        panic!("the only Input answered")
    };
    assert_eq!(answers, vec!["  a b\t ".to_owned()]);

    // A field of spaces only is an answer too, never an empty one.
    let mut state = form_state(vec![text_input("Name")]);
    type_str(&mut state, "   ");
    let SpellbookAction::Answered { answers, .. } = press(&mut state, KeyCode::Enter) else {
        panic!("spaces are an answer")
    };
    assert_eq!(answers, vec!["   ".to_owned()]);
}

#[test]
fn s4_the_text_bound_counts_characters_not_bytes() {
    let mut state = form_state(vec![text_input("Name")]);
    type_str(&mut state, &"é".repeat(INPUT_MAX_CHARS));
    assert_eq!(
        form(&state).text.chars().count(),
        INPUT_MAX_CHARS,
        "1024 two-byte characters (2048 bytes) all fit"
    );
    assert_eq!(form(&state).note, None);

    // The 1025th character is refused with the note; the field keeps its 1024.
    assert_eq!(
        press(&mut state, KeyCode::Char('é')),
        SpellbookAction::Handled
    );
    assert_eq!(form(&state).text.chars().count(), INPUT_MAX_CHARS);
    assert!(form(&state).note.is_some(), "the 1025th is noted");

    let SpellbookAction::Answered { answers, .. } = press(&mut state, KeyCode::Enter) else {
        panic!("the full field is an answer")
    };
    assert_eq!(answers[0].chars().count(), INPUT_MAX_CHARS);
}

#[test]
fn s6_a_choice_is_answered_only_by_enter_never_by_space() {
    let mut state = form_state(vec![choices_input("Pick", &["one", "two"])]);
    let before = form(&state).clone();
    let action = press(&mut state, KeyCode::Char(' '));
    assert!(
        !matches!(action, SpellbookAction::Answered { .. }),
        "space completes nothing: {action:?}"
    );
    assert_eq!(form(&state), &before, "index, choice and Answers unchanged");

    // Moving the picker does not answer either; `enter` does, with the row it is on.
    assert_eq!(press(&mut state, KeyCode::Down), SpellbookAction::Handled);
    assert_eq!(form(&state).answers, Vec::<String>::new());
    let SpellbookAction::Answered { answers, .. } = press(&mut state, KeyCode::Enter) else {
        panic!("enter answers")
    };
    assert_eq!(answers, vec!["two".to_owned()]);

    // With a later Input, space leaves the cursor on the same Input.
    let mut state = form_state(vec![
        choices_input("Pick", &["one", "two"]),
        text_input("Then"),
    ]);
    assert_eq!(
        press(&mut state, KeyCode::Char(' ')),
        SpellbookAction::Ignored
    );
    assert_eq!(form(&state).index, 0);
    assert_eq!(form(&state).answers, Vec::<String>::new());
    assert_eq!(press(&mut state, KeyCode::Enter), SpellbookAction::Handled);
    assert_eq!(form(&state).index, 1);
    assert_eq!(form(&state).answers, vec!["one".to_owned()]);
}
