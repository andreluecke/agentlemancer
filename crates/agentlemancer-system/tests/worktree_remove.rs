//! Acceptance test for A6 (`ADR-0020`): the argv `git worktree remove` runs with can never
//! carry `-f`/`--force`, structurally — not merely "does not today".

use std::path::PathBuf;

use agentlemancer_core::domain::WorktreeTarget;
use agentlemancer_system::worktree_remove::remove_argv;

#[test]
fn no_force_flag_can_ever_appear_in_the_removal_argv() {
    let Some(target) =
        WorktreeTarget::for_test(PathBuf::from("/repo"), PathBuf::from("/repo/fix-1234"))
    else {
        panic!("a chamber whose toplevel differs from the repo root must mint")
    };
    let argv: Vec<String> = remove_argv(&target)
        .into_iter()
        .map(|arg| arg.to_string_lossy().into_owned())
        .collect();

    assert!(
        !argv.iter().any(|arg| arg == "-f" || arg == "--force"),
        "the argv must never carry a force flag: {argv:?}"
    );
    assert_eq!(
        argv,
        vec!["git", "-C", "/repo", "worktree", "remove", "/repo/fix-1234"],
        "the exact, minimal invocation D9 describes"
    );
}

#[test]
fn the_argv_names_the_worktree_toplevel_not_the_repository_root() {
    // A9's own reminder applies here too: naming the wrong path is a silent, different mistake
    // (a same-basename chamber is a real, tested-elsewhere hazard) — pinned directly on the
    // argv this port actually builds.
    let Some(target) = WorktreeTarget::for_test(
        PathBuf::from("/repo"),
        PathBuf::from("/repo/.worktrees/fix-1234"),
    ) else {
        panic!("a chamber whose toplevel differs from the repo root must mint")
    };
    let argv = remove_argv(&target);
    assert_eq!(
        argv.last().map(|arg| arg.to_string_lossy().into_owned()),
        Some("/repo/.worktrees/fix-1234".to_owned()),
    );
}
