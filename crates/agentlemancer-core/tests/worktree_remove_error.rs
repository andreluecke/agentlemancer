//! Acceptance tests for D16/D17(d) (`ADR-0020`): `WorktreeRemoveError::command_failed` is the
//! *only* place the "is this stderr usable" decision is made, and every variant — usable
//! `CommandFailed` included — renders through `full_in`/`compact_in` in both vocabularies,
//! never through `Display` (which stays pinned to the necromancer column, `ADR-0015`).

use agentlemancer_core::lexicon::Words;
use agentlemancer_core::ports::WorktreeRemoveError;
use std::io;
use std::path::PathBuf;

#[test]
fn usable_stderr_becomes_command_failed_and_is_quoted_verbatim_in_both_vocabularies() {
    let error = WorktreeRemoveError::command_failed(
        vec!["git".to_owned(), "worktree".to_owned(), "remove".to_owned()],
        b"fatal: 'fix-1234' contains modified or untracked files, use --force to delete it",
    );

    assert!(matches!(error, WorktreeRemoveError::CommandFailed { .. }));
    let expected =
        "fatal: 'fix-1234' contains modified or untracked files, use --force to delete it";
    assert_eq!(error.full_in(Words::Necromancer), expected);
    assert_eq!(error.full_in(Words::Plain), expected);
}

#[test]
fn empty_stderr_becomes_command_failed_unusable_never_an_empty_quote() {
    let error = WorktreeRemoveError::command_failed(vec!["git".to_owned()], b"");
    assert!(matches!(
        error,
        WorktreeRemoveError::CommandFailedUnusable { .. }
    ));
    assert!(
        !error.full_in(Words::Necromancer).is_empty(),
        "the structural reason must speak, never render nothing"
    );
}

#[test]
fn whitespace_only_stderr_becomes_command_failed_unusable() {
    let error = WorktreeRemoveError::command_failed(vec!["git".to_owned()], b"   \n\t  ");
    assert!(matches!(
        error,
        WorktreeRemoveError::CommandFailedUnusable { .. }
    ));
}

#[test]
fn invalid_utf8_stderr_becomes_command_failed_unusable_never_a_lossy_quote() {
    let error = WorktreeRemoveError::command_failed(vec!["git".to_owned()], &[0xFF, 0xFE, 0x00]);
    assert!(matches!(
        error,
        WorktreeRemoveError::CommandFailedUnusable { .. }
    ));
}

#[test]
fn every_structural_variant_renders_in_both_vocabularies_and_never_empty() {
    let unavailable = WorktreeRemoveError::Unavailable {
        bin: PathBuf::from("/usr/bin/git"),
        source: io::Error::new(io::ErrorKind::NotFound, "no such file or directory"),
    };
    let folder_gone = WorktreeRemoveError::FolderGone {
        folder: PathBuf::from("/w/proj-fix"),
    };
    let timeout = WorktreeRemoveError::Timeout {
        argv: vec!["git".to_owned()],
        after_millis: 5_000,
    };
    let unusable = WorktreeRemoveError::CommandFailedUnusable {
        argv: vec!["git".to_owned()],
    };

    for error in [&unavailable, &folder_gone, &timeout, &unusable] {
        for words in [Words::Necromancer, Words::Plain] {
            assert!(
                !error.full_in(words).is_empty(),
                "expected a non-empty result"
            );
            assert!(
                !error.compact_in(words).is_empty(),
                "expected a non-empty result"
            );
        }
    }
}

/// `F8-I3`: `Unavailable` was covered only by the exhaustive non-empty loop above, never pinned
/// directly — the D17(d) case a git binary that cannot even be spawned produces. Pins both tiers,
/// both vocabularies, against `agentlemancer_core::ports::WorktreeRemoveError::full_in`/`compact_in`'s
/// own literal text for this variant.
#[test]
fn unavailable_renders_a_distinct_pinned_line_in_both_tiers_and_both_vocabularies() {
    let error = WorktreeRemoveError::Unavailable {
        bin: PathBuf::from("/usr/bin/git"),
        source: io::Error::new(io::ErrorKind::NotFound, "no such file or directory"),
    };

    assert_eq!(
        error.full_in(Words::Necromancer),
        "the worktree could not be removed: /usr/bin/git could not be run"
    );
    assert_eq!(
        error.full_in(Words::Plain),
        "the folder could not be deleted: /usr/bin/git could not be run"
    );
    assert_eq!(error.compact_in(Words::Necromancer), "git could not be run");
    assert_eq!(error.compact_in(Words::Plain), "git could not be run");
}

#[test]
fn full_in_never_calls_display_the_necromancer_column_stays_pinned_there() {
    // D17(d)/ADR-0015: `Display` and `full_in` are allowed to read the same in the necromancer
    // column (nothing forbids that coincidence) but must be reachable independently — this pins
    // that `full_in` exists and answers on its own, not merely that `to_string()` still works.
    let error = WorktreeRemoveError::FolderGone {
        folder: PathBuf::from("/w/proj-fix"),
    };
    assert_ne!(error.full_in(Words::Necromancer), String::new());
    assert_ne!(error.full_in(Words::Plain), String::new());
}

#[test]
fn compact_in_takes_only_the_first_line_of_a_multi_line_git_message() {
    let error = WorktreeRemoveError::command_failed(
        vec!["git".to_owned()],
        b"fatal: not empty\nHint: try again",
    );
    assert_eq!(error.compact_in(Words::Necromancer), "fatal: not empty");
}

/// F18-I1: another program's stderr is bytes reaching our terminal exactly like wave 30's
/// native-title finding — a raw ESC here would speak an escape sequence through `full_in`'s own
/// caller (the notices list) *and*, before this fix, through `compact_in`'s own caller (the
/// footer), which read the raw, unscrubbed bytes directly. Both must scrub, independently of one
/// another and of how the error was constructed.
#[test]
fn full_in_and_compact_in_both_scrub_a_hostile_escape_from_command_failed_stderr() {
    let error = WorktreeRemoveError::command_failed(
        vec!["git".to_owned()],
        b"fatal: refused\x1b]0;pwned\x07",
    );
    let full = error.full_in(Words::Necromancer);
    let compact = error.compact_in(Words::Necromancer);
    assert!(
        !full.contains('\u{1b}'),
        "the ESC must not survive into full_in: {full:?}"
    );
    assert!(
        !compact.contains('\u{1b}'),
        "the ESC must not survive into compact_in: {compact:?}"
    );
    assert!(full.contains("fatal: refused"));
    assert!(compact.contains("fatal: refused"));
}

/// The bidi-format hazard specifically (`U+202E`, category `Cf`, not `Cc` — the exact character
/// wave 30's own title-scrubbing finding named, which a naive `char::is_control` filter would
/// miss). Multi-line, so this also pins that scrubbing runs per line rather than flattening the
/// message the way `scrub_title_text` would.
#[test]
fn full_in_scrubs_a_bidi_override_from_a_multi_line_command_failed_and_keeps_the_newline() {
    let error = WorktreeRemoveError::command_failed(
        vec!["git".to_owned()],
        "fatal: refused\u{202e}reversed\nHint: try --force".as_bytes(),
    );
    let full = error.full_in(Words::Necromancer);
    assert!(
        !full.contains('\u{202e}'),
        "the bidi override must not survive: {full:?}"
    );
    assert_eq!(
        full, "fatal: refusedreversed\nHint: try --force",
        "both lines survive, scrubbed, with the newline between them intact"
    );
}
