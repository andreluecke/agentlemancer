//! Arc 22 slice 3, S3-A1's dispatch half through today's public UI API (ADR-0058): an unmodified digit
//! `1`–`9` on the main screen and in
//! the Spellbook's list is a Spell initiation that opens nothing; `0` and a modified digit cast nothing and say so in
//! the approved words; every text field keeps a typed digit as text; the title screen, Help, the sweep and the prune
//! handle a digit exactly as before; the key map lists `0-9`.
//!
//! Black-box: no S3 API is named (D-14) — an initiation is `KeyOutcome::Spellbook(_)`, whatever its
//! variant. The journeys J67–J70 prove what the shell does with it.

#[path = "support/scene.rs"]
mod scene;

use std::path::PathBuf;

use agentlemancer_core::domain::{CardState, CryptId, HarnessKind, WorktreeTarget};
use agentlemancer_core::lexicon::Words;
use agentlemancer_core::spell::{SpellContext, SpellFolder, SpellId, SpellbookSnapshot};
use agentlemancer_core::worktree_remove::{
    Answered, BranchChoice, ForceOffer, LockReading, LossSet, ShownDialog, offer_force,
};
use agentlemancer_ui::{
    AnswerForm, FormInput, FormInputKind, KeyCode, KeyEvent, KeyModifiers, KeyOutcome, Overlay,
    Selection, SpellbookAction, SpellbookMode, SpellbookState, ThemeMode, UiState, handle_key,
    handle_spellbook_key, key_help,
};
use scene::{PROJ, Scene, card, id};

const MODES: [ThemeMode; 2] = [ThemeMode::Plain, ThemeMode::Immersive];

/// One repository project, `proj`, with one agent on its main checkout.
fn world() -> Scene {
    Scene::new(vec![(
        card(
            id(HarnessKind::ClaudeCode, "s1"),
            CardState::Idle,
            "agent one",
        ),
        true,
    )])
    .into_repository("proj")
}

fn header() -> Selection {
    Selection::Crypt(CryptId::new(PathBuf::from(PROJ)))
}

fn agent() -> Selection {
    Selection::Card(id(HarnessKind::ClaudeCode, "s1"))
}

/// A UI in `mode`, past its first snapshot, sized, with `selection` selected.
fn ui_in(mode: ThemeMode, selection: Selection) -> UiState {
    let mut ui = UiState::new();
    ui.set_mode(mode);
    ui.set_frame_size(92, 30);
    ui.select(selection);
    ui
}

fn typed(ch: char) -> KeyEvent {
    KeyEvent::new(KeyCode::Char(ch), KeyModifiers::NONE)
}

fn with(ch: char, modifiers: KeyModifiers) -> KeyEvent {
    KeyEvent::new(KeyCode::Char(ch), modifiers)
}

fn flash(ui: &UiState) -> Option<String> {
    ui.flash().map(|flash| flash.text.full.clone())
}

/// N4.
fn zero_words(words: Words) -> &'static str {
    match words {
        Words::Necromancer => "0 casts nothing — a Spell's key is 1-9",
        Words::Plain => "0 sends nothing — a script's key is 1-9",
    }
}

/// N5.
fn modified_words(words: Words, mods: &str, digit: char) -> String {
    match words {
        Words::Necromancer => format!(
            "{mods}+{digit} casts nothing — press {digit} alone to cast the Spell with key {digit}"
        ),
        Words::Plain => format!(
            "{mods}+{digit} sends nothing — press {digit} alone to send the script with key {digit}"
        ),
    }
}

fn empty_book() -> SpellbookState {
    let mut state = SpellbookState::from_snapshot(
        SpellbookSnapshot::Absent {
            folder: SpellFolder::from_untrusted(PathBuf::from("/tmp/spells").as_path()),
        },
        SpellContext::default(),
        None,
    );
    state.width = 92;
    state.viewport_height = 20;
    state
}

#[test]
fn s3_a1_an_unmodified_digit_on_the_main_screen_is_an_initiation_and_opens_nothing() {
    // G15: `1`–`9`, with or without SHIFT (the character binding rule), on a header and on an agent row,
    // in both presentations: a Spellbook outcome for the shell's fresh scan; no overlay, no flash.
    let world = world();
    let view = world.view();
    for mode in MODES {
        for selection in [header(), agent()] {
            for digit in '1'..='9' {
                for modifiers in [KeyModifiers::NONE, KeyModifiers::SHIFT] {
                    let mut ui = ui_in(mode, selection.clone());
                    let outcome = handle_key(with(digit, modifiers), &mut ui, &view);
                    assert!(
                        matches!(outcome, KeyOutcome::Spellbook(_)),
                        "{mode:?} {selection:?} {digit:?} {modifiers:?}: an initiation, got {outcome:?}"
                    );
                    assert_eq!(ui.overlay(), &Overlay::None, "the main screen stays");
                    assert_eq!(flash(&ui), None, "no feedback before the scan answers");
                }
            }
        }
    }
}

#[test]
fn s3_a1_zero_and_a_modified_digit_cast_nothing_and_say_so() {
    // Q38, N4 and N5: at once, no scan; ctrl+0 is still zero's words.
    let world = world();
    let view = world.view();
    for mode in MODES {
        let mut ui = ui_in(mode, agent());
        let words = ui.words();
        let outcome = handle_key(typed('0'), &mut ui, &view);
        assert_eq!(outcome, KeyOutcome::Handled, "{mode:?}: 0");
        assert_eq!(
            flash(&ui).as_deref(),
            Some(zero_words(words)),
            "{mode:?}: N4"
        );

        for (modifiers, spelled) in [
            (KeyModifiers::CONTROL, "ctrl"),
            (KeyModifiers::ALT, "alt"),
            (KeyModifiers::CONTROL | KeyModifiers::ALT, "ctrl+alt"),
        ] {
            let mut ui = ui_in(mode, agent());
            let outcome = handle_key(with('3', modifiers), &mut ui, &view);
            assert_eq!(outcome, KeyOutcome::Handled, "{mode:?} {spelled}+3");
            assert_eq!(
                flash(&ui),
                Some(modified_words(words, spelled, '3')),
                "{mode:?}: N5"
            );
            assert_eq!(ui.overlay(), &Overlay::None);
        }
        let mut ui = ui_in(mode, agent());
        let _ = handle_key(with('0', KeyModifiers::CONTROL), &mut ui, &view);
        assert_eq!(
            flash(&ui).as_deref(),
            Some(zero_words(words)),
            "{mode:?}: ctrl+0"
        );
    }
}

#[test]
fn s3_a1_a_digit_in_the_spellbooks_list_is_an_initiation_and_elsewhere_in_it_is_not() {
    // The list casts; zero answers N4 there too; the transcript does not take digits.
    let world = world();
    let view = world.view();
    for mode in MODES {
        let mut state = empty_book();
        let action = handle_spellbook_key(Some(&mut state), typed('3'), None, 0, 8);
        assert!(
            !matches!(
                action,
                SpellbookAction::Ignored
                    | SpellbookAction::Handled
                    | SpellbookAction::Close
                    | SpellbookAction::Quit
            ),
            "a digit in the list asks the shell to cast: {action:?}"
        );

        let mut ui = ui_in(mode, agent());
        ui.open_spellbook(empty_book());
        let outcome = handle_key(typed('3'), &mut ui, &view);
        assert!(
            matches!(outcome, KeyOutcome::Spellbook(_)),
            "{mode:?}: {outcome:?}"
        );

        let mut ui = ui_in(mode, agent());
        let words = ui.words();
        ui.open_spellbook(empty_book());
        let _ = handle_key(typed('0'), &mut ui, &view);
        assert_eq!(
            flash(&ui).as_deref(),
            Some(zero_words(words)),
            "{mode:?}: N4 in the list"
        );

        let mut transcript = empty_book();
        transcript.mode = SpellbookMode::Transcript;
        let action = handle_spellbook_key(Some(&mut transcript), typed('3'), None, 0, 8);
        assert_eq!(
            action,
            SpellbookAction::Ignored,
            "the transcript takes no digit"
        );
    }
}

#[test]
fn s3_a1_text_fields_keep_a_typed_digit_as_text() {
    // G15 and S1-A8 repeated where a digit's priority could steal text: the Finder's query, the worktree name
    // field, Rename and a Spell's answer field each receive the digit; none is an initiation.
    let world = world();
    let view = world.view();
    for mode in MODES {
        let mut ui = ui_in(mode, agent());
        let _ = handle_key(typed('f'), &mut ui, &view);
        assert!(
            matches!(ui.overlay(), Overlay::Finder { .. }),
            "control: f opens the Finder"
        );
        let outcome = handle_key(typed('3'), &mut ui, &view);
        assert!(!matches!(outcome, KeyOutcome::Spellbook(_)), "{outcome:?}");
        match ui.overlay() {
            Overlay::Finder { query, .. } => assert_eq!(query, "3", "{mode:?}: the query"),
            other => panic!("the Finder stays open: {other:?}"),
        }

        let mut ui = ui_in(mode, header());
        let _ = handle_key(typed('n'), &mut ui, &view);
        assert!(
            matches!(ui.overlay(), Overlay::NewWorktree { .. }),
            "control: n opens the name field: {:?}",
            ui.overlay()
        );
        let outcome = handle_key(typed('3'), &mut ui, &view);
        assert!(!matches!(outcome, KeyOutcome::Spellbook(_)), "{outcome:?}");
        match ui.overlay() {
            Overlay::NewWorktree { input, .. } => assert_eq!(input, "3", "{mode:?}: the name"),
            other => panic!("the name field stays open: {other:?}"),
        }

        let mut ui = ui_in(mode, agent());
        let _ = handle_key(typed('r'), &mut ui, &view);
        assert!(
            matches!(ui.overlay(), Overlay::Rename { .. }),
            "control: r opens Rename: {:?}",
            ui.overlay()
        );
        let outcome = handle_key(typed('3'), &mut ui, &view);
        assert!(!matches!(outcome, KeyOutcome::Spellbook(_)), "{outcome:?}");
        match ui.overlay() {
            Overlay::Rename { input, .. } => assert!(input.ends_with('3'), "{mode:?}: {input:?}"),
            other => panic!("Rename stays open: {other:?}"),
        }

        let mut ui = ui_in(mode, agent());
        let mut book = empty_book();
        book.mode = SpellbookMode::Answering(Box::new(AnswerForm::new(
            SpellId::new(PathBuf::from("/tmp/spells/x.toml")),
            "X".to_owned(),
            "in proj".to_owned(),
            vec![FormInput {
                label: "Branch".to_owned(),
                kind: FormInputKind::Text,
            }],
        )));
        ui.open_spellbook(book);
        for digit in ['1', '2', '0'] {
            let outcome = handle_key(typed(digit), &mut ui, &view);
            assert_eq!(
                outcome,
                KeyOutcome::Handled,
                "{mode:?} {digit:?} is a character"
            );
        }
        match ui.overlay() {
            Overlay::Spellbook(state) => match &state.mode {
                SpellbookMode::Answering(form) => assert_eq!(form.text, "120"),
                other => panic!("still answering: {other:?}"),
            },
            other => panic!("the Spellbook stays open: {other:?}"),
        }
    }
}

/// `d`'s second dialog over a minted offer (the test kit: `ForceOffer` has no other public door).
fn force_offer() -> Box<ForceOffer> {
    let target =
        WorktreeTarget::for_test(PathBuf::from("/w/repo"), PathBuf::from("/w/repo-feat-2"))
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
    Box::new(
        offer_force(&target, &answered, None, loss, &LockReading::Unlocked)
            .unwrap_or_else(|why| panic!("an offer: {why:?}")),
    )
}

#[test]
fn s3_a1_the_forced_deletion_name_field_keeps_a_typed_digit_as_text() {
    // G15, S3-A1: `d`'s second dialog is a text field too. A worktree's basename may end in a digit
    // (`repo-feat-2`), so each digit is a character of the typed name — never a Spell initiation — and a digit with
    // a modifier other than SHIFT is not text and not a cast either.
    let world = world();
    let view = world.view();
    for mode in MODES {
        let mut ui = ui_in(mode, agent());
        ui.open_force_remove(force_offer());
        assert!(
            matches!(ui.overlay(), Overlay::ForceRemove { .. }),
            "control: the second dialog is open: {:?}",
            ui.overlay()
        );
        for digit in ['2', '0', '9'] {
            let outcome = handle_key(typed(digit), &mut ui, &view);
            assert!(
                !matches!(outcome, KeyOutcome::Spellbook(_)),
                "{mode:?} {digit:?}: {outcome:?}"
            );
        }
        let outcome = handle_key(with('3', KeyModifiers::CONTROL), &mut ui, &view);
        assert!(
            !matches!(outcome, KeyOutcome::Spellbook(_)),
            "{mode:?}: ctrl+3 casts nothing here: {outcome:?}"
        );
        match ui.overlay() {
            Overlay::ForceRemove { input, .. } => {
                assert_eq!(
                    input, "209",
                    "{mode:?}: the typed name holds the digits only"
                );
            }
            other => panic!("the second dialog stays open: {other:?}"),
        }
    }
}

#[test]
fn s3_a1_the_title_screen_help_the_sweep_and_the_prune_keep_their_own_handling() {
    // Q38: startup, overlay, sweep and prune precedence preserved.
    let world = world();
    let view = world.view();

    let mut ui = ui_in(ThemeMode::Immersive, agent());
    ui.await_first_snapshot();
    let outcome = handle_key(typed('3'), &mut ui, &view);
    assert_eq!(outcome, KeyOutcome::Handled);
    assert_eq!(
        flash(&ui).as_deref(),
        Some("Still reading Sessions"),
        "the title screen"
    );

    for mode in MODES {
        let mut ui = ui_in(mode, agent());
        let _ = handle_key(typed('?'), &mut ui, &view);
        assert_eq!(ui.overlay(), &Overlay::Help, "control: ? opens Help");
        assert_eq!(handle_key(typed('3'), &mut ui, &view), KeyOutcome::Ignored);
        assert_eq!(ui.overlay(), &Overlay::Help);

        let mut ui = ui_in(mode, header());
        let _ = handle_key(typed('R'), &mut ui, &view);
        assert!(ui.sweep().is_some(), "control: R enters the sweep");
        let outcome = handle_key(typed('3'), &mut ui, &view);
        assert!(!matches!(outcome, KeyOutcome::Spellbook(_)), "{outcome:?}");
        assert!(ui.sweep().is_some(), "the sweep stays");

        let mut ui = ui_in(mode, header());
        let _ = handle_key(typed('P'), &mut ui, &view);
        assert!(
            matches!(ui.overlay(), Overlay::Prune { .. }),
            "control: P opens the prune"
        );
        let outcome = handle_key(typed('3'), &mut ui, &view);
        assert!(!matches!(outcome, KeyOutcome::Spellbook(_)), "{outcome:?}");
        assert!(
            matches!(ui.overlay(), Overlay::Prune { .. }),
            "the prune stays"
        );
    }
}

#[test]
fn s3_a1_the_key_map_lists_the_digits_after_s_in_both_vocabularies() {
    // K0: `0-9` in MORE, right after `S`.
    for (words, effect) in [
        (
            Words::Necromancer,
            "cast the Spell with that key (1-9; bound ones below)",
        ),
        (
            Words::Plain,
            "send the script with that key (1-9; bound ones below)",
        ),
    ] {
        let map = key_help(words);
        let at = map
            .iter()
            .position(|entry| entry.keys == "0-9")
            .unwrap_or_else(|| panic!("{words:?}: no 0-9 entry"));
        assert_eq!(map[at].effect, effect, "{words:?}");
        assert_eq!(map[at - 1].keys, "S", "{words:?}: right after S");
    }
}
