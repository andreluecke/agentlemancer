//! Arc 17 slice 2 (`ADR-0035`): a pull request's review and merge progress, derived from the
//! fields GitHub returned
//! — and a candidate whose review or merge fields could not be read makes the branch's answer
//! Unknown, never a guessed cell.
//!
//! The precedence, first that holds: (1) changes requested, by the decision or any read latest
//! review; (2) any read thread unresolved; (3) either review connection incomplete — never
//! approved, whatever `reviewDecision` says; (4) approved, by the decision or (decision null) any
//! read latest review; (5) none yet. A connection is complete only when it is non-null and its
//! `totalCount` equals the nodes read.

use agentlemancer_core::domain::{InertText, Timestamp};
use agentlemancer_core::git_facts::BranchName;
use agentlemancer_core::github::{
    Checks, Connection, ConnectionSource, GhUnknown, LatestReview, MergeFields, MergeProgress,
    Mergeable, PrCandidate, PrFacts, PrNumber, PrState, QueueEntryState, ReadConnection,
    RepoNameWithOwner, ReviewDecision, ReviewFields, ReviewState, ReviewThread, match_pull_request,
};

// ---------------------------------------------------------------------------------------------
// Fixtures

/// A connection of `read` nodes of `node`, GitHub reporting `total`.
fn read<T: Clone>(total: u32, read: usize, node: T) -> ReadConnection<T> {
    ReadConnection {
        total,
        nodes: vec![node; read],
    }
}

/// `count` latest reviews, every one `state`, all read.
fn reviews(count: usize, state: LatestReview) -> ReadConnection<LatestReview> {
    read(u32::try_from(count).unwrap_or(u32::MAX), count, state)
}

/// `count` threads, every one `thread`, all read.
fn threads(count: usize, thread: ReviewThread) -> ReadConnection<ReviewThread> {
    read(u32::try_from(count).unwrap_or(u32::MAX), count, thread)
}

#[test]
fn more_nodes_than_github_counted_is_not_fully_read_either() {
    // Completeness is equality: a connection holding more nodes than its
    // `totalCount` contradicts itself and is never read as complete (s2-facts F-3).
    assert_eq!(
        review(
            Some(ReviewDecision::Approved),
            read(0, 1, LatestReview::Approved),
            threads(0, ReviewThread::Resolved),
        ),
        ReviewState::NotFullyRead {
            threads: Some(0),
            reviewers: Some(0)
        }
    );
    assert_eq!(
        review(
            Some(ReviewDecision::Approved),
            reviews(0, LatestReview::Approved),
            read(0, 1, ReviewThread::Resolved),
        ),
        ReviewState::NotFullyRead {
            threads: Some(0),
            reviewers: Some(0)
        }
    );
}

/// The precedence over the fields; a connection given bare is non-null, `None` is a `null` one.
fn review(
    decision: Option<ReviewDecision>,
    latest_reviews: impl Into<Option<ReadConnection<LatestReview>>>,
    threads: impl Into<Option<ReadConnection<ReviewThread>>>,
) -> ReviewState {
    ReviewFields {
        decision,
        latest_reviews: latest_reviews.into(),
        threads: threads.into(),
    }
    .state()
}

// ---------------------------------------------------------------------------------------------
// Review state: the five steps in order.

#[test]
fn changes_requested_by_the_decision_or_any_read_review_wins_over_everything_else() {
    // By the decision, beside approving reviews and an open thread.
    assert_eq!(
        review(
            Some(ReviewDecision::ChangesRequested),
            reviews(2, LatestReview::Approved),
            threads(1, ReviewThread::Unresolved),
        ),
        ReviewState::ChangesRequested
    );
    // By one read latest review, even under an APPROVED decision.
    let mut mixed = reviews(3, LatestReview::Approved);
    mixed.nodes[1] = LatestReview::ChangesRequested;
    assert_eq!(
        review(
            Some(ReviewDecision::Approved),
            mixed,
            threads(0, ReviewThread::Resolved)
        ),
        ReviewState::ChangesRequested
    );
    // Known blocking evidence wins over incomplete data, too.
    assert_eq!(
        review(
            Some(ReviewDecision::ChangesRequested),
            None,
            Some(read(150, 100, ReviewThread::Resolved)),
        ),
        ReviewState::ChangesRequested
    );
}

#[test]
fn an_omitted_changes_requested_reviewer_beyond_a_hundred_is_never_approved() {
    // 101 reviewers, the 100 read approve; the 101st, unread, requested changes. GitHub's own
    // decision accounts for every reviewer.
    let hundred_read = Some(read(101, 100, LatestReview::Approved));
    assert_eq!(
        review(
            Some(ReviewDecision::ChangesRequested),
            hundred_read.clone(),
            threads(0, ReviewThread::Resolved),
        ),
        ReviewState::ChangesRequested
    );
    // With no review rule (decision null) the omitted reviewer is not known: not fully read.
    assert_eq!(
        review(None, hundred_read, threads(0, ReviewThread::Resolved)),
        ReviewState::NotFullyRead {
            threads: Some(0),
            reviewers: Some(101),
        }
    );
}

#[test]
fn an_unresolved_read_thread_is_threads_open_even_when_approved() {
    let mut one_open = threads(4, ReviewThread::Resolved);
    one_open.nodes[2] = ReviewThread::Unresolved;
    assert_eq!(
        review(
            Some(ReviewDecision::Approved),
            reviews(1, LatestReview::Approved),
            one_open
        ),
        ReviewState::ThreadsOpen
    );
    // Read evidence of an open thread holds even when more threads exist than were read.
    let mut truncated = read(150, 100, ReviewThread::Resolved);
    truncated.nodes[99] = ReviewThread::Unresolved;
    assert_eq!(
        review(
            Some(ReviewDecision::Approved),
            reviews(1, LatestReview::Approved),
            Some(truncated)
        ),
        ReviewState::ThreadsOpen
    );
}

#[test]
fn more_than_a_hundred_threads_all_read_resolved_is_not_fully_read_never_approved() {
    assert_eq!(
        review(
            Some(ReviewDecision::Approved),
            reviews(1, LatestReview::Approved),
            Some(read(150, 100, ReviewThread::Resolved)),
        ),
        ReviewState::NotFullyRead {
            threads: Some(150),
            reviewers: Some(1),
        }
    );
}

#[test]
fn an_explicit_null_review_threads_is_incomplete_never_complete_and_empty() {
    // With changes requested: the known blocking evidence still shows.
    assert_eq!(
        review(
            Some(ReviewDecision::ChangesRequested),
            reviews(1, LatestReview::ChangesRequested),
            None,
        ),
        ReviewState::ChangesRequested
    );
    // With an APPROVED decision: not fully read, whatever the decision says.
    assert_eq!(
        review(
            Some(ReviewDecision::Approved),
            reviews(1, LatestReview::Approved),
            None,
        ),
        ReviewState::NotFullyRead {
            threads: None,
            reviewers: Some(1),
        }
    );
}

#[test]
fn an_explicit_null_latest_reviews_with_a_null_decision_is_not_fully_read() {
    assert_eq!(
        review(None, None, threads(2, ReviewThread::Resolved)),
        ReviewState::NotFullyRead {
            threads: Some(2),
            reviewers: None,
        }
    );
    // Both null: neither total was reported.
    assert_eq!(
        review(None, None, None),
        ReviewState::NotFullyRead {
            threads: None,
            reviewers: None,
        }
    );
}

#[test]
fn a_hundred_and_one_approving_reviewers_are_not_fully_read_and_a_hundred_are_approved() {
    assert_eq!(
        review(
            Some(ReviewDecision::Approved),
            Some(read(101, 100, LatestReview::Approved)),
            threads(0, ReviewThread::Resolved),
        ),
        ReviewState::NotFullyRead {
            threads: Some(0),
            reviewers: Some(101),
        }
    );
    assert_eq!(
        review(
            Some(ReviewDecision::Approved),
            reviews(100, LatestReview::Approved),
            threads(0, ReviewThread::Resolved),
        ),
        ReviewState::Approved
    );
}

#[test]
fn approved_by_the_decision_or_with_no_decision_by_a_read_review() {
    // The decision, with no review read at all (complete and empty).
    assert_eq!(
        review(
            Some(ReviewDecision::Approved),
            reviews(0, LatestReview::Other),
            threads(0, ReviewThread::Resolved),
        ),
        ReviewState::Approved
    );
    // No review rule: a read approving review, beside a comment.
    let mut approving = reviews(2, LatestReview::Other);
    approving.nodes[0] = LatestReview::Approved;
    assert_eq!(
        review(None, approving, threads(1, ReviewThread::Resolved)),
        ReviewState::Approved
    );
    // A decision that still requires a review is not approved by one approving review.
    assert_eq!(
        review(
            Some(ReviewDecision::ReviewRequired),
            reviews(1, LatestReview::Approved),
            threads(0, ReviewThread::Resolved),
        ),
        ReviewState::NoneYet
    );
    // A decision this build does not know is not "no decision" and not "none yet" either: it
    // was not read, so the review is not fully read, and no approval is read into it.
    assert_eq!(
        review(
            Some(ReviewDecision::Unrecognized),
            reviews(1, LatestReview::Approved),
            threads(0, ReviewThread::Resolved),
        ),
        ReviewState::NotFullyRead {
            threads: Some(0),
            reviewers: Some(1)
        }
    );
}

#[test]
fn otherwise_none_yet() {
    assert_eq!(
        review(
            Some(ReviewDecision::ReviewRequired),
            reviews(0, LatestReview::Other),
            threads(0, ReviewThread::Resolved),
        ),
        ReviewState::NoneYet
    );
    assert_eq!(
        review(
            None,
            reviews(3, LatestReview::Other),
            threads(2, ReviewThread::Resolved)
        ),
        ReviewState::NoneYet
    );
}

#[test]
fn githubs_spellings_are_read_and_any_other_is_unrecognized_or_neutral() {
    assert_eq!(ReviewDecision::parse("APPROVED"), ReviewDecision::Approved);
    assert_eq!(
        ReviewDecision::parse("CHANGES_REQUESTED"),
        ReviewDecision::ChangesRequested
    );
    assert_eq!(
        ReviewDecision::parse("REVIEW_REQUIRED"),
        ReviewDecision::ReviewRequired
    );
    assert_eq!(
        ReviewDecision::parse("approved"),
        ReviewDecision::Unrecognized
    );
    assert_eq!(LatestReview::parse("APPROVED"), LatestReview::Approved);
    assert_eq!(
        LatestReview::parse("CHANGES_REQUESTED"),
        LatestReview::ChangesRequested
    );
    for other in ["COMMENTED", "DISMISSED", "PENDING", "SOMETHING_NEW"] {
        assert_eq!(LatestReview::parse(other), LatestReview::Other, "{other}");
    }
    assert_eq!(ReviewThread::from_resolved(true), ReviewThread::Resolved);
    assert_eq!(ReviewThread::from_resolved(false), ReviewThread::Unresolved);
}

// ---------------------------------------------------------------------------------------------
// Merge state (an open pull request's; merged and closed are `PrState`'s).

fn merge(
    in_merge_queue: bool,
    queue_entry: Option<QueueEntryState>,
    auto_merge: bool,
    mergeable: Mergeable,
) -> MergeProgress {
    MergeFields {
        in_merge_queue,
        queue_entry,
        auto_merge,
        mergeable,
    }
    .progress()
}

#[test]
fn a_queued_entry_in_any_waiting_state_is_queued_and_unmergeable_is_queue_failed() {
    for state in [
        QueueEntryState::Queued,
        QueueEntryState::AwaitingChecks,
        QueueEntryState::Mergeable,
        QueueEntryState::Locked,
    ] {
        assert_eq!(
            merge(true, Some(state), false, Mergeable::Mergeable),
            MergeProgress::Queued,
            "{state:?}"
        );
        // The queue wins over an auto-merge request and a conflict reading.
        assert_eq!(
            merge(true, Some(state), true, Mergeable::Conflicting),
            MergeProgress::Queued,
            "{state:?}"
        );
    }
    assert_eq!(
        merge(
            true,
            Some(QueueEntryState::Unmergeable),
            false,
            Mergeable::Unknown
        ),
        MergeProgress::QueueFailed
    );
}

#[test]
fn auto_merge_is_auto_merge_and_conflicting_only_when_github_says_conflicting() {
    assert_eq!(
        merge(false, None, true, Mergeable::Mergeable),
        MergeProgress::AutoMerge
    );
    assert_eq!(
        merge(false, None, true, Mergeable::Unknown),
        MergeProgress::AutoMerge,
        "UNKNOWN (not computed yet) is no conflict yet"
    );
    assert_eq!(
        merge(false, None, true, Mergeable::Conflicting),
        MergeProgress::Conflicting
    );
}

#[test]
fn otherwise_open_conflicts_without_auto_merge_included() {
    assert_eq!(
        merge(false, None, false, Mergeable::Mergeable),
        MergeProgress::Open
    );
    assert_eq!(
        merge(false, None, false, Mergeable::Conflicting),
        MergeProgress::Open
    );
    // An entry GitHub names while saying the PR is not in the queue is not "queued".
    assert_eq!(
        merge(
            false,
            Some(QueueEntryState::Queued),
            false,
            Mergeable::Mergeable
        ),
        MergeProgress::Open
    );
    // In the queue (GitHub said so) with no readable entry state, or one this build does not
    // know: queued — the queue is where the pull request is, whatever its entry says.
    assert_eq!(
        merge(true, None, false, Mergeable::Mergeable),
        MergeProgress::Queued
    );
    assert_eq!(
        merge(
            true,
            Some(QueueEntryState::Unrecognized),
            true,
            Mergeable::Mergeable
        ),
        MergeProgress::Queued
    );
}

#[test]
fn githubs_merge_spellings_are_read() {
    for (text, state) in [
        ("QUEUED", QueueEntryState::Queued),
        ("AWAITING_CHECKS", QueueEntryState::AwaitingChecks),
        ("MERGEABLE", QueueEntryState::Mergeable),
        ("LOCKED", QueueEntryState::Locked),
        ("UNMERGEABLE", QueueEntryState::Unmergeable),
        ("SOMETHING_NEW", QueueEntryState::Unrecognized),
    ] {
        assert_eq!(QueueEntryState::parse(text), state, "{text}");
    }
    for (text, mergeable) in [
        ("MERGEABLE", Mergeable::Mergeable),
        ("CONFLICTING", Mergeable::Conflicting),
        ("UNKNOWN", Mergeable::Unknown),
        ("SOMETHING_NEW", Mergeable::Unknown),
    ] {
        assert_eq!(Mergeable::parse(text), mergeable, "{text}");
    }
}

// ---------------------------------------------------------------------------------------------
// The matched pull request carries both; an unreadable one is the branch's Unknown.

const PUSH_REPO: &str = "contributor/project";

fn candidate(
    review: Result<ReviewState, GhUnknown>,
    merge: Result<MergeProgress, GhUnknown>,
) -> PrCandidate {
    PrCandidate {
        number: PrNumber::new(7),
        state: PrState::Open,
        draft: false,
        url: InertText::from_untrusted("https://github.com/contributor/project/pull/7"),
        created_at: Timestamp::new(10),
        head_ref: BranchName::new("feat".to_owned()),
        head_repository: Some(RepoNameWithOwner::new(PUSH_REPO.to_owned())),
        head_oid: None,
        checks: Checks::None,
        review,
        merge,
    }
}

fn matched(candidates: Vec<PrCandidate>) -> Result<PrFacts, GhUnknown> {
    let total = u32::try_from(candidates.len()).unwrap_or(u32::MAX);
    match_pull_request(
        &RepoNameWithOwner::new(PUSH_REPO.to_owned()),
        &BranchName::new("feat".to_owned()),
        &Connection {
            source: ConnectionSource::Push,
            total,
            nodes: candidates,
            error: false,
        },
        None,
    )
}

#[test]
fn the_branchs_own_pr_carries_its_review_and_merge_not_a_newer_strangers() {
    // A newer candidate from another repository under the same branch name (a fork) carries
    // different review and merge states; the branch's answer is its own PR's, never the
    // stranger's (s2-facts F-4: a selection, not a forwarding).
    let mut stranger = candidate(Ok(ReviewState::ThreadsOpen), Ok(MergeProgress::AutoMerge));
    stranger.head_repository = Some(RepoNameWithOwner::new("stranger/project".to_owned()));
    stranger.created_at = Timestamp::new(20);
    match matched(vec![
        stranger,
        candidate(Ok(ReviewState::Approved), Ok(MergeProgress::Queued)),
    ]) {
        Ok(PrFacts::PullRequest(pull)) => {
            assert_eq!(pull.review, ReviewState::Approved);
            assert_eq!(pull.merge, MergeProgress::Queued);
        }
        other => panic!("the branch's own pull request, got {other:?}"),
    }
}

#[test]
fn an_unreadable_review_or_merge_on_the_match_is_the_branchs_unknown_never_a_guess() {
    // The absent `reviewThreads` beside CHANGES_REQUESTED: the adapter could not read the
    // review, so the branch reads Unknown and the cells fall back to "no PR".
    assert_eq!(
        matched(vec![candidate(
            Err(GhUnknown::NotUnderstood),
            Ok(MergeProgress::Open)
        )]),
        Err(GhUnknown::NotUnderstood)
    );
    assert_eq!(
        matched(vec![candidate(
            Ok(ReviewState::Approved),
            Err(GhUnknown::NotUnderstood)
        )]),
        Err(GhUnknown::NotUnderstood)
    );
    // A candidate that does not match never decides the branch's answer.
    let mut stranger = candidate(Err(GhUnknown::NotUnderstood), Err(GhUnknown::NotUnderstood));
    stranger.head_repository = Some(RepoNameWithOwner::new("stranger/project".to_owned()));
    stranger.created_at = Timestamp::new(20);
    assert!(matches!(
        matched(vec![
            stranger,
            candidate(Ok(ReviewState::NoneYet), Ok(MergeProgress::Open))
        ]),
        Ok(PrFacts::PullRequest(_))
    ));
}
