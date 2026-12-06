//! ADR-0055 (as amended): the loss set the typed confirmation re-checks at submission is
//! compared byte for byte, and git's `submodule status`
//! bytes are part of it. A change of only those bytes — the same porcelain bytes and the same
//! populated paths — must make the two readings differ, so the submission is refused.
//!
//! The end-to-end counterpart (folder, private repository, listing and refs unchanged) is
//! `crates/agentlemancer-e2e/tests/forced_remove_journey.rs`
//! (`j54_changed_submodule_bytes_with_unchanged_status_and_paths_write_nothing`).

use agentlemancer_core::worktree_remove::{LossReading, LossSet};

const DIRTY: &[u8] = b"1 .M N... 100644 100644 100644 aaaa bbbb f.txt\0";

fn read(submodule_line: &str) -> LossSet {
    match LossSet::parse(
        DIRTY.to_vec(),
        format!("{submodule_line}\n").into_bytes(),
        |_| Ok(true),
    ) {
        LossReading::Read(set) => set,
        LossReading::Unread { found } => panic!("a readable loss set, got unread: {found}"),
    }
}

fn line(prefix: char, commit: char, describe: &str) -> String {
    format!("{prefix}{} sub ({describe})", commit.to_string().repeat(40))
}

#[test]
fn only_changed_submodule_status_bytes_make_a_reading_differ() {
    let dialog = read(&line(' ', '1', "heads/main"));

    // Control: the identical bytes are the same reading.
    assert!(dialog.same_bytes(&read(&line(' ', '1', "heads/main"))));

    for (what, changed) in [
        ("the checkout moved (+)", line('+', '1', "heads/main")),
        ("another recorded commit", line(' ', '2', "heads/main")),
        ("a moved describe", line(' ', '1', "heads/other")),
        ("a tag-derived describe", line(' ', '1', "j54-tag")),
    ] {
        let now = read(&changed);
        // The oracle's premise: nothing but the raw submodule bytes differs.
        assert_eq!(now.submodules(), dialog.submodules(), "{what}");
        assert_eq!(now.counts(), dialog.counts(), "{what}");
        assert!(!dialog.same_bytes(&now), "{what}");
        assert!(!now.same_bytes(&dialog), "{what}");
    }
}
