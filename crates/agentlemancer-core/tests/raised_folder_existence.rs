//! ADR-0022: the predicate that says whether a Raised Card's own folder resolution answers,
//! definitively, that the folder exists.
//!
//! **Tri-state, not `bool`.** A `bool` version of this predicate was rejected in review: its own
//! wiring instructions inverted it (`exists: !folder_missing(outcome)`), which read
//! `RepoOutcome::Unresolved` — "the probe could not answer" — as the *positive* claim
//! `exists: true`. `Option<bool>` makes that mistake unspellable: `None` is the only shape "we do
//! not know" can take, and a caller cannot negate it into an answer.
//!
//! These are unit tests of the predicate alone. The composition seam it feeds — a Raised row's
//! folder fact reaching the Finder's drawn marker — is proven end to end in
//! `crates/agentlemancer-ui/tests/finder_raised_gone_folder.rs`, which calls
//! `agentlemancer_core::finder::raised_folder_facts` (built on this predicate), applies its answer
//! through the real, unmodified `Enrichment::record`, and reads the real, unmodified
//! `CatalogView::finder_cards`'s `folder_missing` field — so passing every test in *this* file is
//! deliberately not sufficient on its own to prove A1; the other file is what does that.

use std::path::PathBuf;

use agentlemancer_core::reconcile::{RepoOutcome, repo_outcome_exists};

fn root(path: &str) -> PathBuf {
    PathBuf::from(path)
}

#[test]
fn a_gone_folder_definitively_does_not_exist() {
    assert_eq!(repo_outcome_exists(&RepoOutcome::FolderGone), Some(false));
}

#[test]
fn a_repository_definitively_exists() {
    let outcome = RepoOutcome::Repository {
        root: root("/w/proj"),
        toplevel: root("/w/proj"),
        worktree: None,
    };
    assert_eq!(repo_outcome_exists(&outcome), Some(true));
}

#[test]
fn a_plain_non_repository_folder_definitively_exists() {
    assert_eq!(repo_outcome_exists(&RepoOutcome::PlainFolder), Some(true));
}

#[test]
fn a_broken_worktree_link_still_means_the_folder_itself_exists() {
    // The probe read the folder's own `.git` file to learn its pointer no longer resolves — that
    // read is only possible because the folder is there. Only the worktree's *link* is broken.
    let outcome = RepoOutcome::WorktreeLinkBroken {
        gitdir: root("/w/proj/.git/worktrees/fix"),
    };
    assert_eq!(repo_outcome_exists(&outcome), Some(true));
}

#[test]
fn a_probe_that_could_not_answer_claims_neither_existence_nor_absence() {
    // D2's "an unprobed folder is not a missing one" cuts both ways: it is not a *present* one
    // either. `None`, never `Some(true)` and never `Some(false)`.
    let outcome = RepoOutcome::Unresolved {
        expected: "git rev-parse --show-toplevel to succeed or say plainly it is not a repository"
            .to_owned(),
        found: "git timed out".to_owned(),
    };
    assert_eq!(repo_outcome_exists(&outcome), None);
}
