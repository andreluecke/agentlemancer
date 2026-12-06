//! `ADR-0055`'s pure pieces: the loss set parsed from git's own bytes, the offer's reasons and the
//! second dialog's words.

use std::path::{Path, PathBuf};

use super::{
    Answered, ForceOffer, LockReading, LossReading, LossSet, NoForce, ShownDialog, offer_force,
};
use crate::domain::WorktreeTarget;
use crate::git_facts::{BranchName, Oid};
use crate::lexicon::Words;
use crate::worktree_remove::{BranchChoice, BranchLine, MergeEvidence};

fn nul(records: &[&str]) -> Vec<u8> {
    let mut bytes = Vec::new();
    for record in records {
        bytes.extend_from_slice(record.as_bytes());
        bytes.push(0);
    }
    bytes
}

#[expect(
    clippy::unnecessary_wraps,
    reason = "the closure shape `LossSet::parse` takes"
)]
fn checkout(_: &Path) -> Result<bool, String> {
    Ok(true)
}

fn read(porcelain: Vec<u8>, submodules: &str) -> LossSet {
    match LossSet::parse(porcelain, submodules.as_bytes().to_vec(), checkout) {
        LossReading::Read(set) => set,
        LossReading::Unread { found } => panic!("expected a loss set, got unread: {found}"),
    }
}

fn unread(porcelain: Vec<u8>, submodules: &str) -> String {
    match LossSet::parse(porcelain, submodules.as_bytes().to_vec(), checkout) {
        LossReading::Unread { found } => found,
        LossReading::Read(set) => panic!("expected unread, got {set:?}"),
    }
}

const HASH: &str = "1111111111111111111111111111111111111111";

#[test]
fn each_record_kind_counts_in_its_own_column_and_its_path_once() {
    let set = read(
        nul(&[
            "1 .M N... 100644 100644 100644 aaaa bbbb modified.txt",
            "1 A. N... 000000 100644 100644 aaaa bbbb staged.txt",
            "1 MM N... 100644 100644 100644 aaaa bbbb both.txt",
            "u UU N... 100644 100644 100644 100644 aaaa bbbb cccc conflict.txt",
            "? untracked file.txt",
            "! ignored.log",
        ]),
        "",
    );
    let counts = set.counts();
    assert_eq!(
        (counts.modified, counts.staged, counts.untracked),
        (3, 3, 1),
        "an unmerged path counts as both modified and staged, an ignored one is not counted"
    );
    let (shown, more) = set.shown();
    let shown: Vec<&str> = shown.iter().filter_map(|path| path.to_str()).collect();
    assert_eq!(
        shown,
        [
            "modified.txt",
            "staged.txt",
            "both.txt",
            "conflict.txt",
            "untracked file.txt"
        ]
    );
    assert_eq!(more, 0);
    assert!(!set.is_empty());
}

#[test]
fn an_empty_status_is_an_empty_set_and_an_ignored_file_alone_is_nothing() {
    assert!(read(Vec::new(), "").is_empty());
    assert!(read(nul(&["! ignored.log"]), "").is_empty());
}

#[test]
fn the_first_eight_distinct_paths_are_shown_and_the_rest_counted() {
    let records: Vec<String> = (0..11).map(|n| format!("? file-{n}.txt")).collect();
    let refs: Vec<&str> = records.iter().map(String::as_str).collect();
    let set = read(nul(&refs), "");
    let (shown, more) = set.shown();
    assert_eq!(shown.len(), 8);
    assert_eq!(more, 3);
    assert_eq!(set.counts().untracked, 11, "the counts are complete");
}

#[test]
fn a_path_with_bytes_that_are_not_text_is_kept_raw() {
    let mut bytes = b"? bad-".to_vec();
    bytes.extend_from_slice(&[0xff, b'.', b't']);
    bytes.push(0);
    let set = read(bytes, "");
    let (shown, _) = set.shown();
    assert_eq!(shown.len(), 1);
    assert!(shown[0].to_str().is_none(), "never made lossy for equality");
}

#[test]
fn an_unknown_or_truncated_record_is_unread_never_empty() {
    assert_eq!(
        unread(nul(&["# branch.head main"]), ""),
        "unknown status record"
    );
    assert_eq!(
        unread(nul(&["1 .M N... 1 2 3"]), ""),
        "unknown status record"
    );
    assert_eq!(
        unread(nul(&["1 xx N... 100644 100644 100644 a b f"]), ""),
        "unknown status record"
    );
    assert_eq!(unread(nul(&[""]), ""), "unknown status record");
    assert_eq!(
        unread(b"? no-terminator".to_vec(), ""),
        "unknown status record",
        "a trailing byte without its NUL"
    );
}

#[test]
fn a_rename_record_skips_its_original_path_field() {
    let set = read(
        nul(&[
            "2 R. N... 100644 100644 100644 aaaa bbbb R100 new.txt",
            "old.txt",
            "? other.txt",
        ]),
        "",
    );
    assert_eq!(set.counts().staged, 1);
    let (shown, _) = set.shown();
    assert_eq!(shown.len(), 2);
}

#[test]
fn only_submodules_with_a_checkout_are_populated_whatever_their_prefix() {
    let status = format!(
        " {HASH} populated (heads/main)\n-{HASH} never-initialised\n-{HASH} inactive-populated\n+{HASH} moved (v1)\n"
    );
    let reading = LossSet::parse(Vec::new(), status.into_bytes(), |relative| {
        Ok(matches!(
            relative.to_str(),
            Some("populated" | "inactive-populated")
        ))
    });
    let LossReading::Read(set) = reading else {
        panic!("expected a loss set");
    };
    let names: Vec<&str> = set
        .submodules()
        .iter()
        .filter_map(|path| path.to_str())
        .collect();
    assert_eq!(
        names,
        ["populated", "inactive-populated"],
        "`-` is asked like every prefix: an inactive submodule can hold a checkout; a folder \
         without one is not populated"
    );
    assert!(!set.is_empty());
}

#[test]
fn a_submodule_line_that_does_not_parse_or_a_folder_that_cannot_be_read_is_unread() {
    assert_eq!(
        unread(Vec::new(), "garbage\n"),
        "unknown submodule status line"
    );
    assert_eq!(
        unread(Vec::new(), &format!(" {HASH} sub")),
        "unknown submodule status line",
        "a line without its newline"
    );
    let status = format!(" {HASH} sub\n").into_bytes();
    let reading = LossSet::parse(Vec::new(), status, |_| Err("permission denied".to_owned()));
    assert_eq!(
        reading,
        LossReading::Unread {
            found: "permission denied".to_owned()
        },
        "never read as not populated"
    );
}

#[test]
fn a_describe_with_a_space_paren_inside_a_path_takes_the_last_one() {
    let status = format!(" {HASH} odd (name)/sub (heads/main)\n").into_bytes();
    let LossReading::Read(set) = LossSet::parse(Vec::new(), status, checkout) else {
        panic!("expected a loss set");
    };
    assert_eq!(set.submodules(), [PathBuf::from("odd (name)/sub")]);
}

#[test]
fn same_bytes_compares_status_bytes_only_never_content() {
    let a = read(nul(&["1 .M N... 100644 100644 100644 aaaa bbbb f.txt"]), "");
    // A same-status edit: git's bytes for the path are identical, so nothing differs. This is
    // ADR-0055's amended residual, not protection.
    let same = read(nul(&["1 .M N... 100644 100644 100644 aaaa bbbb f.txt"]), "");
    assert!(a.same_bytes(&same));
    let other_path = read(nul(&["1 .M N... 100644 100644 100644 aaaa bbbb g.txt"]), "");
    assert!(!a.same_bytes(&other_path));
    let more = read(
        nul(&[
            "1 .M N... 100644 100644 100644 aaaa bbbb f.txt",
            "? new.txt",
        ]),
        "",
    );
    assert!(!a.same_bytes(&more), "a path that appeared");
    let status = read(nul(&["1 M. N... 100644 100644 100644 aaaa bbbb f.txt"]), "");
    assert!(!a.same_bytes(&status), "a status that changed");
}

fn target(toplevel: &[u8]) -> WorktreeTarget {
    use std::os::unix::ffi::OsStrExt as _;
    WorktreeTarget::mint(
        PathBuf::from("/w/repo"),
        PathBuf::from(std::ffi::OsStr::from_bytes(toplevel)),
    )
    .unwrap_or_else(|| panic!("a linked worktree"))
}

fn oid(digit: char) -> Oid {
    Oid::parse(&digit.to_string().repeat(40)).unwrap_or_else(|| panic!("a full id"))
}

fn answered() -> Answered {
    Answered::for_test(
        BranchChoice::Checked {
            branch: BranchName::new("feat".to_owned()),
            tip: oid('a'),
        },
        ShownDialog {
            branch: Some(BranchLine::Proven {
                branch: BranchName::new("feat".to_owned()),
                evidence: MergeEvidence::Landed {
                    base: BranchName::new("main".to_owned()),
                },
                checked: true,
            }),
            open_panes: (1, vec!["ψ feat".to_owned()]),
            buried: 2,
        },
    )
}

fn dirty() -> LossReading {
    LossReading::Read(read(
        nul(&["1 .M N... 100644 100644 100644 aaaa bbbb f.txt"]),
        "",
    ))
}

fn offer(toplevel: &[u8], loss: LossReading, lock: &LockReading) -> Result<ForceOffer, NoForce> {
    offer_force(
        &target(toplevel),
        &answered(),
        Some("fatal: contains modified or untracked files".to_owned()),
        loss,
        lock,
    )
}

#[test]
fn a_known_loss_on_an_unlocked_worktree_with_a_text_name_offers_the_raw_basename() {
    let made = offer(b"/w/repo-feat", dirty(), &LockReading::Unlocked);
    let Ok(made) = made else {
        panic!("an offer: {made:?}");
    };
    assert_eq!(made.name(), "repo-feat");
    assert_eq!(made.target().toplevel(), Path::new("/w/repo-feat"));
    assert_eq!(
        made.answered(),
        &answered(),
        "the first answer travels whole"
    );
}

#[test]
fn each_reason_for_no_offer_is_decided_in_order() {
    let clean = LossReading::Read(read(Vec::new(), ""));
    let unreadable = || LossReading::Unread {
        found: "git status exited 128".to_owned(),
    };
    let unread_lock = LockReading::Unread {
        found: "no entry".to_owned(),
    };
    assert_eq!(
        offer(b"/w/repo-\xff", dirty(), &LockReading::Locked).err(),
        Some(NoForce::NameNotText),
        "the name first, even when it is also locked"
    );
    assert_eq!(
        offer(b"/w/repo-\x1b[2J", dirty(), &LockReading::Unlocked).err(),
        Some(NoForce::NameNotText),
        "a control character in the basename"
    );
    assert_eq!(
        offer(b"/w/repo-feat", dirty(), &LockReading::Locked).err(),
        Some(NoForce::Locked)
    );
    assert_eq!(
        offer(b"/w/repo-feat", dirty(), &unread_lock).err(),
        Some(NoForce::Unread)
    );
    assert_eq!(
        offer(b"/w/repo-feat", unreadable(), &LockReading::Unlocked).err(),
        Some(NoForce::Unread)
    );
    assert_eq!(
        offer(b"/w/repo-feat", clean, &LockReading::Unlocked).err(),
        Some(NoForce::NotUncommittedWork)
    );
    for (reason, words) in [
        (NoForce::NameNotText, "its name is not valid text"),
        (NoForce::Locked, "it is locked"),
        (
            NoForce::NotUncommittedWork,
            "git refused for a reason other than uncommitted work",
        ),
        (NoForce::Unread, "what it holds could not be read"),
    ] {
        assert_eq!(reason.reason(), words);
        assert_eq!(
            reason.line(),
            format!("no forced deletion is offered: {words}")
        );
    }
}

#[test]
fn the_second_dialogs_body_is_the_designs_in_both_vocabularies() {
    let porcelain = nul(&[
        "1 .M N... 100644 100644 100644 aaaa bbbb a.txt",
        "1 A. N... 000000 100644 100644 aaaa bbbb b.txt",
        "? c.txt",
    ]);
    let status = format!(" {HASH} sub (heads/main)\n");
    let LossReading::Read(loss) = LossSet::parse(porcelain, status.into_bytes(), checkout) else {
        panic!("a loss set");
    };
    let made = offer_force(
        &target(b"/w/repo-feat"),
        &answered(),
        Some("fatal: first\nsecond line\n".to_owned()),
        LossReading::Read(loss),
        &LockReading::Unlocked,
    );
    let Ok(made) = made else {
        panic!("an offer: {made:?}");
    };
    let plain = made.lines(Words::Plain, " · ", " — ");
    assert_eq!(
        plain,
        [
            "Delete the worktree \"repo-feat\" and its uncommitted work?",
            "git refused: fatal: first",
            "  second line",
            "This deletes, with no undo:",
            "  1 modified · 1 staged · 1 untracked",
            "  a.txt",
            "  b.txt",
            "  c.txt",
            "  submodule sub — its repository and every commit only it holds",
            "[x] also delete branch feat (merged: landed on main)",
            "1 open pane stays: ψ feat",
            "2 dead rows in it are hidden with it",
        ]
    );
    let dark = made.lines(Words::Necromancer, " · ", " — ");
    assert_eq!(dark[..11], plain[..11], "only the Dead-Card line differs");
    assert_eq!(dark[11], "2 Dead Cards in it are Buried with it");
    let ascii = made.lines(Words::Plain, " - ", " - ");
    assert_eq!(ascii[4], "  1 modified - 1 staged - 1 untracked");
    assert_eq!(
        ascii[8],
        "  submodule sub - its repository and every commit only it holds"
    );
}

#[test]
fn every_populated_submodule_gets_its_own_destructive_warning_in_both_vocabularies() {
    let status = format!(" {HASH} one (heads/main)\n {HASH} two/inner (heads/main)\n");
    let LossReading::Read(loss) = LossSet::parse(Vec::new(), status.into_bytes(), checkout) else {
        panic!("a loss set");
    };
    let made = offer_force(
        &target(b"/w/repo-feat"),
        &answered(),
        Some("fatal: x".to_owned()),
        LossReading::Read(loss),
        &LockReading::Unlocked,
    );
    let Ok(made) = made else {
        panic!("an offer: {made:?}");
    };
    for words in [Words::Plain, Words::Necromancer] {
        let lines = made.lines(words, " · ", " — ");
        for path in ["one", "two/inner"] {
            let want =
                format!("  submodule {path} — its repository and every commit only it holds");
            assert!(
                lines.contains(&want),
                "{words:?}: no warning for {path} in {lines:?}"
            );
        }
    }
}

#[test]
fn nothing_readable_from_git_and_more_than_eight_paths_read_in_the_designs_words() {
    let records: Vec<String> = (0..10).map(|n| format!("? p{n}")).collect();
    let refs: Vec<&str> = records.iter().map(String::as_str).collect();
    let loss = LossReading::Read(read(nul(&refs), ""));
    let made = offer_force(
        &target(b"/w/repo-feat"),
        &answered(),
        None,
        loss,
        &LockReading::Unlocked,
    );
    let Ok(made) = made else {
        panic!("an offer: {made:?}");
    };
    let lines = made.lines(Words::Plain, " · ", " — ");
    assert_eq!(lines[1], "git refused and wrote no readable message");
    assert!(lines.contains(&"  and 2 more".to_owned()));
    assert_eq!(
        lines.iter().filter(|line| line.starts_with("  p")).count(),
        8
    );
}

#[test]
fn foreign_text_in_the_dialog_is_inert() {
    let loss = LossReading::Read(read(nul(&["? \u{1b}[31mred.txt"]), ""));
    let made = offer_force(
        &target(b"/w/repo-feat"),
        &answered(),
        Some("fatal: \u{1b}[2Jbad".to_owned()),
        loss,
        &LockReading::Unlocked,
    );
    let Ok(made) = made else {
        panic!("an offer");
    };
    for line in made.lines(Words::Plain, " · ", " — ") {
        assert!(!line.contains('\u{1b}'), "{line:?}");
    }
}
