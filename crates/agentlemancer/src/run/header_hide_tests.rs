//! The project header's `h` through the shell (`ADR-0031`): the `(no folder)` refusal and a
//! landed hide driven by the key itself. A child of `run`, like `archive_undo_tests` whose fixture
//! it reuses: it reads `Shell::tracking`, `Shell::store` and `Shell::undo`, which no external test
//! can reach.

use super::archive_undo_tests::shell_over;
use agentlemancer_core::domain::{Crypt, CryptId, CryptKind};
use agentlemancer_core::plan::{Intent, RefusalReason, UndoCandidate};
use agentlemancer_ui::{FlashTone, KeyCode, KeyEvent, KeyModifiers, Selection, ShakeTarget};
use std::path::PathBuf;
use tempfile::TempDir;

fn temp_dir() -> TempDir {
    match TempDir::new() {
        Ok(dir) => dir,
        Err(error) => panic!("a temp dir must be creatable, got {error:?}"),
    }
}

fn header(id: &CryptId, title: &str, kind: CryptKind) -> Crypt {
    Crypt {
        id: id.clone(),
        title: title.to_owned(),
        kind,
        hidden: false,
        chambers: Vec::new(),
        cards: Vec::new(),
    }
}

/// The state file's bytes, or `None` when it has never been written.
fn state_bytes(shell: &super::Shell) -> Option<Vec<u8>> {
    std::fs::read(shell.store.state_path()).ok()
}

/// The refusal's whole visible effect: nothing hidden in memory or on disk, no undo slot, the
/// `(no folder)` header shaking, and the footer saying why (the default hint mode shows a
/// refusal kind in full the first time).
fn assert_no_folder_hide_refused(shell: &super::Shell, before: Option<&[u8]>) {
    let no_folder = CryptId::new(PathBuf::new());
    assert!(shell.tracking.crypts_hidden().is_empty());
    assert_eq!(
        state_bytes(shell).as_deref(),
        before,
        "nothing is persisted"
    );
    assert!(shell.undo.is_none(), "a refusal earns no undo slot");
    assert_eq!(
        shell.ui.shake().map(|shake| &shake.target),
        Some(&ShakeTarget::Crypt(no_folder)),
        "the header the key was pressed on shakes"
    );
    let Some(flash) = shell.ui.flash() else {
        panic!("the refusal must say why");
    };
    assert_eq!(flash.tone, FlashTone::Refused);
    assert_eq!(
        flash.text.full,
        RefusalReason::CannotHideNoFolder.full_in(shell.ui.words())
    );
}

#[test]
fn hiding_the_no_folder_project_is_refused_and_nothing_is_persisted() {
    let dir = temp_dir();
    let mut shell = shell_over(&dir, &[]);
    let before = state_bytes(&shell);

    shell.act(Intent::HideCrypt {
        crypt: CryptId::new(PathBuf::new()),
    });

    assert_no_folder_hide_refused(&shell, before.as_deref());
}

#[test]
fn h_on_the_no_folder_header_takes_the_same_refusal_path() {
    let dir = temp_dir();
    let mut shell = shell_over(&dir, &[]);
    let no_folder = CryptId::new(PathBuf::new());
    shell.derived.crypts = vec![header(&no_folder, "(no folder)", CryptKind::NoFolder)];
    shell.ui.select(Selection::Crypt(no_folder));
    let before = state_bytes(&shell);

    let _ = shell.on_key(KeyEvent::new(KeyCode::Char('h'), KeyModifiers::NONE));

    assert_no_folder_hide_refused(&shell, before.as_deref());
}

#[test]
fn h_on_a_project_header_hides_it_in_memory_and_on_disk_and_fills_the_undo_slot() {
    let dir = temp_dir();
    let mut shell = shell_over(&dir, &[]);
    let project = CryptId::new(PathBuf::from("/w/old-thing"));
    shell.derived.crypts = vec![header(&project, "old-thing", CryptKind::Folder)];
    shell.ui.select(Selection::Crypt(project.clone()));

    let _ = shell.on_key(KeyEvent::new(KeyCode::Char('h'), KeyModifiers::NONE));

    assert!(shell.tracking.crypts_hidden().contains(&project));
    let on_disk = match shell.store.load() {
        Ok(state) => state,
        Err(error) => panic!("the state file must load, got {error:?}"),
    };
    assert!(on_disk.crypts_hidden().contains(&project), "persisted");
    assert_eq!(
        shell.undo,
        Some(UndoCandidate::HideCrypt { crypt: project }),
        "the header hide is what `u` undoes next"
    );
}

/// The hide earns `u`, so the footer says so — the generic "saved" names no undo — in both
/// vocabularies, from the title the header showed.
#[test]
fn a_header_hide_footer_names_the_project_and_the_undo() {
    for (words, expected) in [
        (
            agentlemancer_core::lexicon::Words::Necromancer,
            "hid the Crypt \"old-thing\" · u to undo",
        ),
        (
            agentlemancer_core::lexicon::Words::Plain,
            "hid the project \"old-thing\" · u to undo",
        ),
    ] {
        let dir = temp_dir();
        let mut shell = shell_over(&dir, &[]);
        shell.ui.set_mode(match words {
            agentlemancer_core::lexicon::Words::Plain => agentlemancer_ui::ThemeMode::Plain,
            agentlemancer_core::lexicon::Words::Necromancer => {
                agentlemancer_ui::ThemeMode::Immersive
            }
        });
        let project = CryptId::new(PathBuf::from("/w/old-thing"));
        shell.derived.crypts = vec![header(&project, "old-thing", CryptKind::Folder)];
        shell.ui.select(Selection::Crypt(project));

        let _ = shell.on_key(KeyEvent::new(KeyCode::Char('h'), KeyModifiers::NONE));

        let Some(flash) = shell.ui.flash() else {
            panic!("a landed hide must leave a flash, words={words:?}");
        };
        assert_eq!(flash.tone, FlashTone::Done);
        assert_eq!(flash.text.full, expected, "words={words:?}");
        assert_eq!(flash.text.compact, expected, "words={words:?}");
    }
}
