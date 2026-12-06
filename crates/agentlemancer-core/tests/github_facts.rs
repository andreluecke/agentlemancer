//! Arc 16 slice 5 (`ADR-0034`): the pure GitHub facts — git's push destination read
//! from R44's two calls (bytes in, value out, R45's rules), pull-request matching over the push
//! repository's and its parent's connections (R13, step0 F-3), applicability from positive
//! evidence (R25, step0 F-2), and check grouping.
//!
//! The git outputs below are the shapes measured for R44 and R45 (git 2.56.0); the
//! real-git half of the same cases runs in `crates/agentlemancer-e2e/tests/worktree_facts.rs`.

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;

use agentlemancer_core::domain::{
    CardId, Chamber, ChamberId, CryptId, HarnessKind, InertText, ListingProvenance, Location,
    SessionId, SessionListing, TickId, Timestamp, TrackingState, TrackingStateParts, TreeKind,
    WorktreeBadge,
};
use agentlemancer_core::events_fold::FoldedEvents;
use agentlemancer_core::git_facts::{
    BaseBranch, BaseSource, BranchName, ChamberEntry, ChamberFacts, ChamberObservation,
    CryptObservation, FolderPresence, GitAnswer, GitFailure, Inapplicable, Listing, Oid,
    RemoteName,
};
use agentlemancer_core::github::{
    AnswerKey, BranchAsk, BranchEpoch, BranchEpochs, CheckCounts, Checks, Connection,
    ConnectionSource, GH_BRANCHES_PER_CALL, GH_CALL_GAP_MILLIS, GH_RATE_FLOOR, GH_TTL_MILLIS,
    GhAsk, GhRound, GhSchedule, GhStep, GhUnknown, GithubFacts, GithubHost, GithubHosts,
    GithubRepo, MergeProgress, Observed, PrAnswer, PrApplicability, PrCandidate, PrFacts,
    PrInapplicable, PrNumber, PrState, RateReading, RemoteUrl, RepoAsk, RepoCall,
    RepoNameWithOwner, ResolvedPush, ReviewState, RollupState, TipFingerprint, group_checks,
    match_pull_request, parse_push_destination, parse_push_urls, parse_remote_url,
    pr_applicability,
};
use agentlemancer_core::lineage::LineageResolution;
use agentlemancer_core::ports::{HarnessObservation, HarnessReach};
use agentlemancer_core::reconcile::{
    PortReach, Reconciled, RepoOutcome, RepoResolution, TickSnapshot, TtyProcessReach, reconcile,
};
use agentlemancer_core::rules::RuleSet;
use agentlemancer_core::tick_schedule::{ElapsedMillis, SampleReach};

// ---------------------------------------------------------------------------------------------
// R44 call 1: `for-each-ref` with R45's seven fields.

/// One `for-each-ref` line: refname | push | push:remotename | push:remoteref | upstream |
/// upstream:remotename | upstream:remoteref.
fn ref_row(fields: [&str; 7]) -> String {
    format!("{}\n", fields.join("\0"))
}

fn branch(name: &str) -> BranchName {
    BranchName::new(name.to_owned())
}

fn remote(name: &str) -> RemoteName {
    RemoteName::new(name.to_owned())
}

fn destination(requested: &str, stdout: &str) -> Result<(RemoteName, BranchName), GhUnknown> {
    parse_push_destination(&branch(requested), stdout.as_bytes())
}

fn pushes_to(remote_name: &str, pushed: &str) -> (RemoteName, BranchName) {
    (remote(remote_name), branch(pushed))
}

#[test]
fn rule_three_an_upstream_push_names_the_upstreams_remote_side_branch_never_the_tracking_ref() {
    // `main` tracks `origin/main` under `simple`.
    let plain = ref_row([
        "refs/heads/main",
        "refs/remotes/origin/main",
        "origin",
        "",
        "refs/remotes/origin/main",
        "origin",
        "refs/heads/main",
    ]);
    assert_eq!(destination("main", &plain), Ok(pushes_to("origin", "main")));

    // r9 F-1: fetch `+refs/heads/*:refs/remotes/origin/prefix/*` → `main`, never `prefix/main`.
    let prefix = ref_row([
        "refs/heads/main",
        "refs/remotes/origin/prefix/main",
        "origin",
        "",
        "refs/remotes/origin/prefix/main",
        "origin",
        "refs/heads/main",
    ]);
    assert_eq!(
        destination("main", &prefix),
        Ok(pushes_to("origin", "main"))
    );

    // fetch `+refs/heads/main:refs/remotes/origin/not-main` → `main`, never `not-main`.
    let renamed_tracking = ref_row([
        "refs/heads/main",
        "refs/remotes/origin/not-main",
        "origin",
        "",
        "refs/remotes/origin/not-main",
        "origin",
        "refs/heads/main",
    ]);
    assert_eq!(
        destination("main", &renamed_tracking),
        Ok(pushes_to("origin", "main"))
    );

    // Local `ren` tracks `origin/other-name` under `push.default = upstream`: the pushed name
    // differs from the local one.
    let ren = ref_row([
        "refs/heads/ren",
        "refs/remotes/origin/other-name",
        "origin",
        "",
        "refs/remotes/origin/other-name",
        "origin",
        "refs/heads/other-name",
    ]);
    assert_eq!(
        destination("ren", &ren),
        Ok(pushes_to("origin", "other-name"))
    );
}

#[test]
fn rule_two_an_explicit_push_refspec_names_the_pushed_branch() {
    // Prefix fetch, `remote.origin.push = refs/heads/main:refs/heads/actual-head`.
    let explicit = ref_row([
        "refs/heads/main",
        "refs/remotes/origin/prefix/actual-head",
        "origin",
        "refs/heads/actual-head",
        "refs/remotes/origin/prefix/main",
        "origin",
        "refs/heads/main",
    ]);
    assert_eq!(
        destination("main", &explicit),
        Ok(pushes_to("origin", "actual-head"))
    );

    // `remote.origin.push = refs/heads/*:refs/heads/x/*`.
    let glob = ref_row([
        "refs/heads/main",
        "refs/remotes/origin/prefix/x/main",
        "origin",
        "refs/heads/x/main",
        "refs/remotes/origin/prefix/main",
        "origin",
        "refs/heads/main",
    ]);
    assert_eq!(
        destination("main", &glob),
        Ok(pushes_to("origin", "x/main"))
    );
}

#[test]
fn rule_four_a_destination_without_a_remote_side_branch_is_unnamed_never_the_local_name() {
    // `ren` under `current`: push and upstream differ, no `push:remoteref`.
    let current = ref_row([
        "refs/heads/ren",
        "refs/remotes/origin/ren",
        "origin",
        "",
        "refs/remotes/origin/other-name",
        "origin",
        "refs/heads/other-name",
    ]);
    assert_eq!(
        destination("ren", &current),
        Err(GhUnknown::PushBranchUnnamed)
    );

    // Triangular `tri` under `current`: the push remote is not the upstream's.
    let triangular = ref_row([
        "refs/heads/tri",
        "refs/remotes/fork/tri",
        "fork",
        "",
        "refs/remotes/origin/tri",
        "origin",
        "refs/heads/tri",
    ]);
    assert_eq!(
        destination("tri", &triangular),
        Err(GhUnknown::PushBranchUnnamed)
    );

    // `solo`, no upstream, `current`.
    let solo = ref_row([
        "refs/heads/solo",
        "refs/remotes/origin/solo",
        "",
        "",
        "",
        "",
        "",
    ]);
    assert_eq!(
        destination("solo", &solo),
        Err(GhUnknown::PushBranchUnnamed)
    );

    // A pushed ref outside `refs/heads/`, by either rule.
    let tag_push = ref_row([
        "refs/heads/main",
        "refs/remotes/origin/main",
        "origin",
        "refs/tags/v1",
        "refs/remotes/origin/main",
        "origin",
        "refs/heads/main",
    ]);
    assert_eq!(
        destination("main", &tag_push),
        Err(GhUnknown::PushBranchUnnamed)
    );
    let odd_upstream = ref_row([
        "refs/heads/main",
        "refs/remotes/origin/main",
        "origin",
        "",
        "refs/remotes/origin/main",
        "origin",
        "refs/pull/1/head",
    ]);
    assert_eq!(
        destination("main", &odd_upstream),
        Err(GhUnknown::PushBranchUnnamed)
    );
}

#[test]
fn rule_one_an_empty_push_is_no_destination() {
    // `nopush` under `simple`, and the triangular `tri` under `simple` (which names its push
    // remote but no destination).
    let nopush = ref_row(["refs/heads/nopush", "", "", "", "", "", ""]);
    assert_eq!(
        destination("nopush", &nopush),
        Err(GhUnknown::NoPushDestination)
    );
    let tri = ref_row([
        "refs/heads/tri",
        "",
        "fork",
        "",
        "refs/remotes/origin/tri",
        "origin",
        "refs/heads/tri",
    ]);
    assert_eq!(destination("tri", &tri), Err(GhUnknown::NoPushDestination));
}

#[test]
fn only_the_exact_refname_row_answers_and_a_descendant_never_stands_in_for_a_gone_branch() {
    // r9 F-2: asked `parent`, which does not exist, while `parent/child` does.
    let child = ref_row([
        "refs/heads/parent/child",
        "refs/remotes/origin/parent/child",
        "origin",
        "",
        "refs/remotes/origin/parent/child",
        "origin",
        "refs/heads/parent/child",
    ]);
    assert_eq!(destination("parent", &child), Err(GhUnknown::BranchGone));

    // With both rows, `parent`'s row only — whichever order git prints them in.
    let own = ref_row([
        "refs/heads/parent",
        "refs/remotes/origin/parent",
        "origin",
        "",
        "refs/remotes/origin/parent",
        "origin",
        "refs/heads/parent",
    ]);
    for stdout in [format!("{own}{child}"), format!("{child}{own}")] {
        assert_eq!(
            destination("parent", &stdout),
            Ok(pushes_to("origin", "parent"))
        );
    }

    // No output at all: the branch is gone.
    assert_eq!(destination("main", ""), Err(GhUnknown::BranchGone));
}

#[test]
fn a_remote_whose_name_has_a_slash_is_taken_from_gits_own_field() {
    let slashy = ref_row([
        "refs/heads/slashy",
        "refs/remotes/team/up/slashy",
        "team/up",
        "",
        "refs/remotes/team/up/slashy",
        "team/up",
        "refs/heads/slashy",
    ]);
    assert_eq!(
        destination("slashy", &slashy),
        Ok(pushes_to("team/up", "slashy"))
    );
}

#[test]
fn a_malformed_exact_row_is_unresolved_never_guessed() {
    let short = "refs/heads/main\0refs/remotes/origin/main\0origin\n";
    assert_eq!(destination("main", short), Err(GhUnknown::PushUnresolved));
    let not_text = b"refs/heads/main\0refs/remotes/origin/\xff\0origin\0\0x\0origin\0y\n";
    assert_eq!(
        parse_push_destination(&branch("main"), not_text),
        Err(GhUnknown::PushUnresolved)
    );
}

// ---------------------------------------------------------------------------------------------
// R44 call 2: `remote get-url --push --all`.

fn repo(owner: &str, name: &str) -> GithubRepo {
    GithubRepo {
        host: GithubHost::github_com(),
        owner: owner.to_owned(),
        name: name.to_owned(),
    }
}

/// The GitHub Enterprise host the `[github] hosts` cases configure.
const GHE: &str = "ghe.example.com";

fn ghe() -> GithubHost {
    match GithubHost::parse(GHE) {
        Ok(host) => host,
        Err(refusal) => panic!("{GHE} is a bare hostname: {refusal:?}"),
    }
}

fn ghe_repo(owner: &str, name: &str) -> GithubRepo {
    GithubRepo {
        host: ghe(),
        ..repo(owner, name)
    }
}

/// R44 call 2 with no `[github] hosts` entry: github.com alone.
fn urls(remote_name: &str, stdout: &str) -> Result<GithubRepo, GhUnknown> {
    parse_push_urls(
        &remote(remote_name),
        stdout.as_bytes(),
        &GithubHosts::default(),
    )
}

/// R44 call 2 with [`GHE`] configured.
fn ghe_urls(stdout: &str) -> Result<GithubRepo, GhUnknown> {
    parse_push_urls(
        &remote("origin"),
        stdout.as_bytes(),
        &GithubHosts::new(&[ghe()]),
    )
}

/// `ADR-0048`: a configured Enterprise host is read in exactly github.com's measured forms; the
/// same URLs with no `[github] hosts` entry are on no GitHub host, and github.com is unchanged.
#[test]
fn a_configured_enterprise_host_reads_like_github_com_and_an_unlisted_one_is_not_github() {
    for url in [
        "https://ghe.example.com/common/project.git",
        "https://someone:token@GHE.example.com/common/project",
        "ssh://git@ghe.example.com/common/project.git",
        "ssh://git@ghe.example.com:2222/common/project",
        "git@ghe.example.com:common/project.git",
        "ghe.example.com:common/project",
    ] {
        let line = format!("{url}\n");
        assert_eq!(ghe_urls(&line), Ok(ghe_repo("common", "project")), "{url}");
        assert!(
            matches!(
                urls("origin", &line),
                Err(GhUnknown::NotGitHub { ref host, .. })
                    if host.as_str().eq_ignore_ascii_case(GHE)
            ),
            "unlisted, {url} is on no GitHub host: {:?}",
            urls("origin", &line)
        );
    }
    for url in [
        "git://ghe.example.com/o/r.git",
        "http://ghe.example.com/o/r",
        "https://ghe.example.com/o/r/extra",
    ] {
        assert_eq!(
            ghe_urls(&format!("{url}\n")),
            Err(GhUnknown::UnparsedUrl {
                remote: remote("origin")
            }),
            "{url}"
        );
    }
    assert_eq!(
        ghe_urls("git@github.com:common/project.git\n"),
        Ok(repo("common", "project")),
        "github.com is a GitHub host beside the configured one"
    );
}

/// `ADR-0048`: the host is part of a repository's identity.
#[test]
fn one_owner_and_name_on_github_com_and_an_enterprise_host_are_two_repositories() {
    let hosts = GithubHosts::new(&[ghe()]);
    let dotcom = parse_remote_url("https://github.com/common/project.git", &hosts);
    let enterprise = parse_remote_url("git@ghe.example.com:Common/Project.git", &hosts);
    assert!(!dotcom.same_destination(&enterprise));
    assert!(!repo("common", "project").same_repository(&ghe_repo("common", "project")));
    assert_eq!(
        ghe_urls(
            "https://github.com/common/project.git\nhttps://ghe.example.com/common/project.git\n"
        ),
        Err(GhUnknown::AmbiguousPushUrls {
            remote: remote("origin")
        })
    );
    // The control: two spellings on the one host are one repository.
    assert_eq!(
        ghe_urls(
            "https://ghe.example.com/common/project.git\ngit@GHE.example.com:Common/Project\n"
        ),
        Ok(ghe_repo("common", "project"))
    );
}

#[test]
fn the_three_measured_forms_name_one_github_repository() {
    for url in [
        "https://github.com/common/project.git",
        "https://github.com/common/project",
        "git@github.com:common/project.git",
        "git@github.com:common/project",
        "ssh://git@github.com/common/project.git",
        "ssh://git@github.com:22/common/project",
    ] {
        assert_eq!(
            urls("origin", &format!("{url}\n")),
            Ok(repo("common", "project")),
            "{url}"
        );
    }
    assert_eq!(
        urls("team/up", "https://github.com/team/up.git\n"),
        Ok(repo("team", "up"))
    );
}

#[test]
fn several_urls_are_one_repository_only_when_they_name_the_same_one() {
    // Two forms, one repository (GitHub compares without regard to case).
    assert_eq!(
        urls(
            "origin",
            "https://github.com/contributor/fork.git\ngit@github.com:Contributor/Fork\n"
        ),
        Ok(repo("contributor", "fork"))
    );
    // Two repositories.
    assert_eq!(
        urls(
            "origin",
            "https://github.com/one/project.git\nhttps://github.com/two/project.git\n"
        ),
        Err(GhUnknown::AmbiguousPushUrls {
            remote: remote("origin")
        })
    );
    // A github.com URL beside one elsewhere is two repositories too.
    assert_eq!(
        urls(
            "origin",
            "https://github.com/one/project.git\nhttps://gitlab.com/one/project.git\n"
        ),
        Err(GhUnknown::AmbiguousPushUrls {
            remote: remote("origin")
        })
    );
}

#[test]
fn a_lan_ssh_remote_and_a_local_bare_remote_are_not_github() {
    assert_eq!(
        urls("lan", "ssh://someone@192.0.2.30/srv/git/topocraft-rs\n"),
        Err(GhUnknown::NotGitHub {
            remote: remote("lan"),
            host: InertText::from_untrusted("192.0.2.30"),
        })
    );
    assert_eq!(
        urls("origin", "/tmp/estate/remote.git\n"),
        Err(GhUnknown::NotGitHub {
            remote: remote("origin"),
            host: InertText::from_untrusted("a local path"),
        })
    );
    assert_eq!(
        parse_remote_url("file:///tmp/estate/remote.git", &GithubHosts::default()),
        RemoteUrl::Elsewhere {
            host: "a local path".to_owned(),
            location: "/tmp/estate/remote.git".to_owned(),
        }
    );
    assert_eq!(
        parse_remote_url("git@gitlab.example:team/x.git", &GithubHosts::default()),
        RemoteUrl::Elsewhere {
            host: "gitlab.example".to_owned(),
            location: "ssh://gitlab.example/~/team/x.git".to_owned(),
        }
    );
}

/// F-3 (slice-5 review): R44's "URLs name more than one repository" holds off github.com too;
/// a foreign destination keeps enough identity to tell two repositories apart.
#[test]
fn several_foreign_repositories_are_ambiguous_and_one_spelled_twice_is_not() {
    let ambiguous = Err(GhUnknown::AmbiguousPushUrls {
        remote: remote("origin"),
    });
    assert_eq!(
        urls(
            "origin",
            "https://gitlab.com/one/project.git\nhttps://gitlab.com/two/project.git\n"
        ),
        ambiguous,
        "one host, two repositories"
    );
    assert_eq!(
        urls(
            "origin",
            "ssh://git@first.invalid/one/project.git\nssh://git@second.invalid/one/project.git\n"
        ),
        ambiguous,
        "two hosts"
    );
    assert_eq!(
        urls("origin", "/srv/one.git\n/srv/two.git\n"),
        ambiguous,
        "two local paths"
    );
    // The control: one foreign repository spelled several ways git reaches identically (host
    // case, user and credentials, a trailing `/`) is one destination.
    assert_eq!(
        urls(
            "origin",
            "https://gitlab.com/one/project.git\nhttps://user:secret@GitLab.com/one/project.git/\n"
        ),
        Err(GhUnknown::NotGitHub {
            remote: remote("origin"),
            host: InertText::from_untrusted("gitlab.com"),
        })
    );
    // A local repository as a path and as the `file://` URL of the same path.
    assert_eq!(
        urls(
            "origin",
            "/srv/one.git\nfile:///srv/one.git\n/srv/one.git/\n"
        ),
        Err(GhUnknown::NotGitHub {
            remote: remote("origin"),
            host: InertText::from_untrusted("a local path"),
        })
    );
}

/// slice5-r2 F-2: a path on this machine names a directory exactly; `push` and `push.git`, or
/// an absolute and a relative spelling, are two repositories, never one.
#[test]
fn two_local_directories_that_differ_by_dot_git_or_by_a_leading_slash_are_ambiguous() {
    let ambiguous = Err(GhUnknown::AmbiguousPushUrls {
        remote: remote("origin"),
    });
    for (stdout, what) in [
        ("/srv/push\n/srv/push.git\n", "a literal .git suffix"),
        (
            "/srv/push.git\nfile:///srv/push\n",
            "a file URL without the suffix",
        ),
        ("/srv/push.git\nsrv/push.git\n", "absolute and relative"),
        (
            "file:///srv/push.git\nsrv/push.git\n",
            "a file URL and a relative path",
        ),
    ] {
        assert_eq!(urls("origin", stdout), ambiguous, "{what}");
    }
}

/// slice5-r3 F-2: on another host, a path is the server's to interpret. `push` and `push.git`,
/// another port, another transport or a home-relative against an absolute path may be two
/// repositories, so they are never equated; only what git reaches identically is.
#[test]
fn a_foreign_destination_is_compared_by_transport_host_port_and_literal_path() {
    let ambiguous = Err(GhUnknown::AmbiguousPushUrls {
        remote: remote("origin"),
    });
    for (stdout, what) in [
        (
            "ssh://git@lan.invalid/srv/push\nssh://git@lan.invalid/srv/push.git\n",
            "one ssh host, push and push.git",
        ),
        (
            "https://git.example/one/project.git\nhttps://git.example/one/project\n",
            "one https host, with and without .git",
        ),
        (
            "ssh://lan.invalid/srv/push.git\nssh://lan.invalid:2222/srv/push.git\n",
            "another port",
        ),
        (
            "https://git.example/x.git\nhttp://git.example/x.git\n",
            "another transport",
        ),
        (
            "lan.invalid:srv/push.git\nlan.invalid:/srv/push.git\n",
            "home-relative and absolute scp paths",
        ),
    ] {
        assert_eq!(urls("origin", stdout), ambiguous, "{what}");
    }

    let one = Err(GhUnknown::NotGitHub {
        remote: remote("origin"),
        host: InertText::from_untrusted("lan.invalid"),
    });
    for (stdout, what) in [
        (
            "ssh://git@lan.invalid/srv/push.git\nssh://alice@LAN.invalid/srv/push.git/\n",
            "user, host case and a trailing slash",
        ),
        (
            "lan.invalid:/srv/push.git\nssh://lan.invalid/srv/push.git\n",
            "an absolute scp path and its ssh URL",
        ),
        (
            "lan.invalid:srv/push.git\nssh://lan.invalid/~/srv/push.git\ngit+ssh://lan.invalid/~/srv/push.git\n",
            "a home-relative scp path, its ssh URL and git's ssh synonym",
        ),
    ] {
        assert_eq!(urls("origin", stdout), one, "{what}");
    }
}

#[test]
fn a_github_url_outside_the_measured_forms_is_not_understood() {
    for url in [
        "git://github.com/o/r.git",
        "http://github.com/o/r",
        "https://github.com/o",
        "https://github.com/o/r/extra",
        "https://github.com/o/r?tab=x",
        "git@github.com:o/r/x.git",
        "https://github.com/../r",
    ] {
        assert_eq!(
            urls("origin", &format!("{url}\n")),
            Err(GhUnknown::UnparsedUrl {
                remote: remote("origin")
            }),
            "{url}"
        );
    }
    assert_eq!(urls("origin", ""), Err(GhUnknown::PushUnresolved));
}

#[test]
fn credentials_in_a_url_never_reach_any_value() {
    let secret = "ghp_s3cr3tTOKEN";
    let github = urls(
        "origin",
        &format!("https://someone:{secret}@github.com/o/r.git\n"),
    );
    assert_eq!(github, Ok(repo("o", "r")));
    let elsewhere = urls(
        "origin",
        &format!("https://someone:{secret}@gitlab.com:8443/o/r.git\n"),
    );
    assert_eq!(
        elsewhere,
        Err(GhUnknown::NotGitHub {
            remote: remote("origin"),
            host: InertText::from_untrusted("gitlab.com"),
        })
    );
    let unparsed = urls(
        "origin",
        &format!("https://someone:{secret}@github.com/o\n"),
    );
    for value in [
        format!("{github:?}"),
        format!("{elsewhere:?}"),
        format!("{unparsed:?}"),
    ] {
        assert!(!value.contains(secret), "{value}");
        assert!(!value.contains("someone"), "{value}");
    }
}

#[test]
fn a_hostile_host_is_minted_inert() {
    let answer = urls("origin", "ssh://evil\u{1b}[2Jhost/x/y\n");
    match answer {
        Err(GhUnknown::NotGitHub { host, .. }) => {
            assert!(!host.as_str().contains('\u{1b}'), "{host:?}");
        }
        other => panic!("not github, got {other:?}"),
    }
}

// ---------------------------------------------------------------------------------------------
// R13: matching over connections.

const PUSH_REPO: &str = "contributor/project";

fn name_with_owner(text: &str) -> RepoNameWithOwner {
    RepoNameWithOwner::new(text.to_owned())
}

fn candidate(number: u64, created: i64, head: &str, head_repo: Option<&str>) -> PrCandidate {
    PrCandidate {
        number: PrNumber::new(number),
        state: PrState::Open,
        draft: false,
        url: InertText::from_untrusted(&format!("https://github.com/x/y/pull/{number}")),
        created_at: Timestamp::new(created),
        head_ref: branch(head),
        head_repository: head_repo.map(name_with_owner),
        head_oid: None,
        checks: Checks::None,
        review: Ok(ReviewState::NoneYet),
        merge: Ok(MergeProgress::Open),
    }
}

fn connection(source: ConnectionSource, total: u32, nodes: Vec<PrCandidate>) -> Connection {
    Connection {
        source,
        total,
        nodes,
        error: false,
    }
}

fn number_of(facts: &Result<PrFacts, GhUnknown>) -> Option<u64> {
    match facts {
        Ok(PrFacts::PullRequest(pull)) => Some(pull.number.get()),
        Ok(PrFacts::NoPullRequest) | Err(_) => None,
    }
}

#[test]
fn a_match_needs_the_pushed_name_and_the_push_repositorys_canonical_name() {
    let push = name_with_owner(PUSH_REPO);
    let own = connection(
        ConnectionSource::Push,
        3,
        vec![
            // The local name, not the pushed one: never a match.
            candidate(3, 30, "ren", Some(PUSH_REPO)),
            candidate(2, 20, "other-name", Some(PUSH_REPO)),
            candidate(1, 10, "other-name", None),
        ],
    );
    let found = match_pull_request(&push, &branch("other-name"), &own, None);
    assert_eq!(number_of(&found), Some(2), "{found:?}");
    let by_local = match_pull_request(&push, &branch("ren"), &own, None);
    assert_eq!(
        number_of(&by_local),
        Some(3),
        "the control: asked by that name it matches"
    );

    // A renamed repository: GitHub's canonical name is what matches, not the URL's.
    let renamed = connection(
        ConnectionSource::Push,
        1,
        vec![candidate(4, 40, "feat", Some("Contributor/New-Name"))],
    );
    assert_eq!(
        number_of(&match_pull_request(
            &name_with_owner("Contributor/New-Name"),
            &branch("feat"),
            &renamed,
            None
        )),
        Some(4)
    );

    // `headRepository: null` (deleted) never matches; the connection is complete, so "no PR".
    let deleted = connection(
        ConnectionSource::Push,
        1,
        vec![candidate(5, 50, "feat", None)],
    );
    assert_eq!(
        match_pull_request(&push, &branch("feat"), &deleted, None),
        Ok(PrFacts::NoPullRequest)
    );
}

#[test]
fn a_forks_pr_under_the_same_name_is_rejected_and_the_parents_own_pr_is_accepted() {
    let push = name_with_owner(PUSH_REPO);
    let own = connection(ConnectionSource::Push, 0, vec![]);
    let parent = connection(
        ConnectionSource::Parent,
        2,
        vec![
            candidate(9, 90, "main", Some("stranger/project")),
            candidate(8, 80, "main", Some(PUSH_REPO)),
        ],
    );
    let found = match_pull_request(&push, &branch("main"), &own, Some(&parent));
    assert_eq!(number_of(&found), Some(8), "{found:?}");

    let only_stranger = connection(
        ConnectionSource::Parent,
        1,
        vec![candidate(9, 90, "main", Some("stranger/project"))],
    );
    assert_eq!(
        match_pull_request(&push, &branch("main"), &own, Some(&only_stranger)),
        Ok(PrFacts::NoPullRequest)
    );
}

#[test]
fn the_newest_match_over_both_connections_wins() {
    let push = name_with_owner(PUSH_REPO);
    let own = connection(
        ConnectionSource::Push,
        1,
        vec![candidate(1, 10, "feat", Some(PUSH_REPO))],
    );
    let parent = connection(
        ConnectionSource::Parent,
        1,
        vec![candidate(7, 70, "feat", Some(PUSH_REPO))],
    );
    assert_eq!(
        number_of(&match_pull_request(
            &push,
            &branch("feat"),
            &own,
            Some(&parent)
        )),
        Some(7)
    );
}

#[test]
fn a_truncated_connection_whose_oldest_read_is_older_than_the_match_proves_it() {
    let push = name_with_owner(PUSH_REPO);
    let own = connection(
        ConnectionSource::Push,
        9,
        vec![
            candidate(15, 150, "feat", Some(PUSH_REPO)),
            candidate(14, 140, "feat", Some("a/b")),
            candidate(13, 130, "feat", Some("c/d")),
            candidate(12, 120, "feat", Some("e/f")),
            candidate(11, 110, "feat", Some("g/h")),
        ],
    );
    assert_eq!(
        number_of(&match_pull_request(&push, &branch("feat"), &own, None)),
        Some(15)
    );
}

/// F-4 (slice-5 review): "strictly before". A truncated connection whose oldest read candidate
/// was created at the same instant as the match could hold an unread one at that instant too.
#[test]
fn a_truncated_connection_whose_oldest_read_ties_the_match_proves_nothing() {
    let push = name_with_owner(PUSH_REPO);
    // In the match's own connection.
    let own = connection(
        ConnectionSource::Push,
        6,
        vec![
            candidate(15, 150, "feat", Some(PUSH_REPO)),
            candidate(14, 150, "feat", Some("a/b")),
            candidate(13, 150, "feat", Some("c/d")),
            candidate(12, 150, "feat", Some("e/f")),
            candidate(11, 150, "feat", Some("g/h")),
        ],
    );
    assert_eq!(
        match_pull_request(&push, &branch("feat"), &own, None),
        Err(GhUnknown::IncompleteCandidates {
            connection: ConnectionSource::Push,
            total: 6,
            read: 5,
        })
    );

    // In the parent, beside a complete own connection holding the match.
    let own = connection(
        ConnectionSource::Push,
        1,
        vec![candidate(1, 100, "feat", Some(PUSH_REPO))],
    );
    let parent = connection(
        ConnectionSource::Parent,
        7,
        (0..5)
            .map(|index| candidate(200 - index, 100, "feat", Some("stranger/project")))
            .collect(),
    );
    assert_eq!(
        match_pull_request(&push, &branch("feat"), &own, Some(&parent)),
        Err(GhUnknown::IncompleteCandidates {
            connection: ConnectionSource::Parent,
            total: 7,
            read: 5,
        })
    );
    // The control: one millisecond older, and the window proves the match.
    let older = connection(
        ConnectionSource::Parent,
        7,
        (0..5)
            .map(|index| candidate(200 - index, 99, "feat", Some("stranger/project")))
            .collect(),
    );
    assert_eq!(
        number_of(&match_pull_request(
            &push,
            &branch("feat"),
            &own,
            Some(&older)
        )),
        Some(1)
    );
}

#[test]
fn the_step0_two_source_counterexample_is_incomplete_never_the_older_pr() {
    // own = {#1 matching, created 1, total 1}; parent = five non-matching fork PRs created
    // 100…96, total 6.
    let push = name_with_owner(PUSH_REPO);
    let own = connection(
        ConnectionSource::Push,
        1,
        vec![candidate(1, 1, "main", Some(PUSH_REPO))],
    );
    let parent = connection(
        ConnectionSource::Parent,
        6,
        (0..5)
            .map(|index| {
                candidate(
                    100 - index,
                    i64::try_from(100 - index).unwrap_or_default(),
                    "main",
                    Some("stranger/project"),
                )
            })
            .collect(),
    );
    assert_eq!(
        match_pull_request(&push, &branch("main"), &own, Some(&parent)),
        Err(GhUnknown::IncompleteCandidates {
            connection: ConnectionSource::Parent,
            total: 6,
            read: 5,
        })
    );
}

#[test]
fn no_match_with_a_truncated_connection_is_unknown_never_no_pr() {
    let push = name_with_owner(PUSH_REPO);
    let own = connection(
        ConnectionSource::Push,
        7,
        (0..5)
            .map(|index| {
                candidate(
                    index,
                    i64::try_from(index).unwrap_or_default(),
                    "main",
                    Some("x/y"),
                )
            })
            .collect(),
    );
    assert_eq!(
        match_pull_request(&push, &branch("main"), &own, None),
        Err(GhUnknown::IncompleteCandidates {
            connection: ConnectionSource::Push,
            total: 7,
            read: 5,
        })
    );
    // A truncated connection that returned nothing proves nothing either.
    let empty = connection(ConnectionSource::Push, 3, vec![]);
    assert_eq!(
        match_pull_request(&push, &branch("main"), &empty, None),
        Err(GhUnknown::IncompleteCandidates {
            connection: ConnectionSource::Push,
            total: 3,
            read: 0,
        })
    );
}

#[test]
fn an_errored_needed_connection_is_unknown_even_beside_a_match() {
    let push = name_with_owner(PUSH_REPO);
    let own = connection(
        ConnectionSource::Push,
        1,
        vec![candidate(1, 10, "main", Some(PUSH_REPO))],
    );
    let parent = Connection::errored(ConnectionSource::Parent);
    assert_eq!(
        match_pull_request(&push, &branch("main"), &own, Some(&parent)),
        Err(GhUnknown::AliasError)
    );
    assert_eq!(
        match_pull_request(
            &push,
            &branch("main"),
            &Connection::errored(ConnectionSource::Push),
            None
        ),
        Err(GhUnknown::AliasError)
    );
}

#[test]
fn the_matched_pr_carries_its_own_state_draft_commit_and_checks() {
    let push = name_with_owner(PUSH_REPO);
    let head = Oid::parse("a2cc1a300f01072e9157b4ca13ba3bc785c58565");
    let mut merged = candidate(22, 10, "fix", Some(PUSH_REPO));
    merged.state = PrState::Merged {
        at: Timestamp::new(99),
    };
    merged.draft = true;
    merged.head_oid.clone_from(&head);
    merged.checks = Checks::Rollup {
        state: RollupState::Failure,
        counts: group_checks(2, &[("FAILURE".to_owned(), 1), ("SUCCESS".to_owned(), 1)]),
    };
    let own = connection(ConnectionSource::Push, 1, vec![merged]);
    match match_pull_request(&push, &branch("fix"), &own, None) {
        Ok(PrFacts::PullRequest(pull)) => {
            assert_eq!(
                pull.state,
                PrState::Merged {
                    at: Timestamp::new(99)
                }
            );
            assert!(pull.draft);
            assert_eq!(pull.head_oid, head);
            assert_eq!(pull.url, "https://github.com/x/y/pull/22");
            assert_eq!(
                pull.checks,
                Checks::Rollup {
                    state: RollupState::Failure,
                    counts: CheckCounts {
                        passed: 1,
                        failed: 1,
                        total: 2,
                        ..CheckCounts::default()
                    }
                }
            );
        }
        other => panic!("the merged PR, got {other:?}"),
    }
}

// ---------------------------------------------------------------------------------------------
// Check grouping.

#[test]
fn every_measured_check_state_lands_in_its_group_and_the_total_is_githubs() {
    let states = [
        ("SUCCESS", 1),
        ("FAILURE", 2),
        ("CANCELLED", 4),
        ("TIMED_OUT", 8),
        ("STARTUP_FAILURE", 16),
        ("ACTION_REQUIRED", 32),
        ("ERROR", 64),
        ("IN_PROGRESS", 128),
        ("QUEUED", 256),
        ("PENDING", 512),
        ("WAITING", 1024),
        ("REQUESTED", 2048),
        ("EXPECTED", 4096),
        ("NEUTRAL", 8192),
        ("SKIPPED", 16384),
        ("STALE", 32768),
        ("COMPLETED", 65536),
        ("SOMETHING_NEW", 131_072),
    ];
    let buckets: Vec<(String, u32)> = states
        .iter()
        .map(|(state, count)| ((*state).to_owned(), *count))
        .collect();
    assert_eq!(
        group_checks(7, &buckets),
        CheckCounts {
            passed: 1,
            failed: 2 + 4 + 8 + 16 + 32 + 64,
            pending: 128 + 256 + 512 + 1024 + 2048 + 4096,
            skipped: 8192 + 16384 + 32768,
            unrecognized: 65536 + 131_072,
            total: 7,
        },
        "the total is GitHub's own count, never the sum"
    );
    assert_eq!(RollupState::parse("SUCCESS"), RollupState::Success);
    assert_eq!(RollupState::parse("EXPECTED"), RollupState::Expected);
    assert_eq!(RollupState::parse("success"), RollupState::Unrecognized);
}

// ---------------------------------------------------------------------------------------------
// R25: applicability, on rows `reconcile` itself produced.

const PROJ: &str = "/w/proj";
const PROJ_FIX: &str = "/w/proj-fix";
const SAMPLED: ElapsedMillis = ElapsedMillis::new(40);
const NOW: i64 = 1_700_000_000_000;
const OID: &str = "a2cc1a300f01072e9157b4ca13ba3bc785c58565";

fn oid() -> Oid {
    match Oid::parse(OID) {
        Some(oid) => oid,
        None => panic!("a full id"),
    }
}

fn path(text: &str) -> PathBuf {
    PathBuf::from(text)
}

fn entry(at: &str, branch_name: Option<&str>, bare: bool) -> ChamberEntry {
    ChamberEntry {
        path: path(at),
        head: (!bare).then(oid),
        branch: branch_name.map(branch),
        bare,
        locked: false,
        prunable: false,
    }
}

fn project(listing: Listing) -> CryptObservation {
    CryptObservation {
        root: CryptId::new(path(PROJ)),
        listing,
        chambers: BTreeMap::from([(
            ChamberId::new(path(PROJ_FIX)),
            ChamberObservation {
                hidden_by_glob: false,
                folder: GitAnswer::known(FolderPresence::Present, SAMPLED),
                created: GitAnswer::known(Timestamp::new(9), SAMPLED),
                facts: ChamberFacts::not_asked(),
            },
        )]),
        base: GitAnswer::known(
            BaseBranch {
                name: branch("main"),
                tip: oid(),
                source: BaseSource::Main,
            },
            SAMPLED,
        ),
        branches: GitAnswer::known(BTreeMap::new(), SAMPLED),
    }
}

fn failure(found: &str) -> GitFailure {
    GitFailure {
        expected: "`git worktree list` to answer".to_owned(),
        found: found.to_owned(),
        at: ElapsedMillis::new(50),
    }
}

/// One reconcile pass over `listing` for `PROJ`; a Raised Card's Session sits in `PROJ_FIX`
/// when `card_in_fix`, so a row the listing lacks is drawn from the Card's folder alone.
fn reconciled(listing: Listing, card_in_fix: bool) -> Reconciled {
    let card = CardId {
        harness: HarnessKind::ClaudeCode,
        session: SessionId::new("wt".to_owned()),
    };
    let sessions = if card_in_fix {
        vec![SessionListing {
            id: card.clone(),
            title: "fix it".to_owned(),
            title_is_derived: false,
            folder: path(PROJ_FIX),
            last_active: Some(Timestamp::new(NOW - 1_000)),
        }]
    } else {
        Vec::new()
    };
    let snapshot = TickSnapshot {
        tick: TickId::new(3),
        now: Timestamp::new(NOW),
        panes: Vec::new(),
        panes_reach: PortReach::Read,
        processes: Vec::new(),
        processes_reach: PortReach::Read,
        tty_processes_reach: TtyProcessReach::EveryTtyAnswered,
        ttyless_processes_reach: SampleReach::Fresh,
        programs: vec![HarnessObservation {
            harness: HarnessKind::ClaudeCode,
            at: Timestamp::new(NOW),
            reach: HarnessReach::Read,
            sessions,
            signals: Vec::new(),
            skipped: Vec::new(),
            lineage: Vec::new(),
            non_sessions: Vec::new(),
        }],
        repos: vec![RepoResolution {
            folder: path(PROJ_FIX),
            outcome: RepoOutcome::Repository {
                root: path(PROJ),
                toplevel: path(PROJ_FIX),
                worktree: Some(WorktreeBadge::from_untrusted("wt", "branch")),
            },
        }],
        spawns: Vec::new(),
        home: None,
        lineage: LineageResolution::default(),
        screens: Vec::new(),
        attended: Vec::new(),
        focus: agentlemancer_core::ports::FocusReading::NoClients,
        delivery_watermark: None,
        plain_folders: BTreeMap::new(),
        crypts: vec![project(listing)],
    };
    let tracking = TrackingState::from_parts(TrackingStateParts {
        tracked: if card_in_fix {
            BTreeSet::from([card])
        } else {
            BTreeSet::new()
        },
        buried: BTreeSet::new(),
        adopted: BTreeSet::new(),
        aliases: BTreeMap::new(),
        group_order: Vec::new(),
        collapsed: BTreeSet::new(),
        card_order: BTreeMap::new(),
        lineage_expanded: BTreeSet::new(),
        seen: BTreeMap::new(),
        crypts_added: BTreeSet::new(),
        crypts_hidden: BTreeSet::new(),
        folded_chambers: std::collections::BTreeSet::new(),
    });
    reconcile(
        &snapshot,
        &FoldedEvents::new(),
        tracking,
        &RuleSet::new(Vec::new()),
    )
}

fn fix_row(reconciled: &Reconciled) -> &Chamber {
    let row = reconciled
        .derived
        .crypts
        .iter()
        .filter(|crypt| crypt.id == CryptId::new(path(PROJ)))
        .flat_map(|crypt| crypt.chambers.iter())
        .find(|row| row.id == ChamberId::new(path(PROJ_FIX)));
    match row {
        Some(row) => row,
        None => panic!("{PROJ_FIX} must be a drawn row"),
    }
}

fn fresh(entries: Vec<ChamberEntry>) -> Listing {
    Listing::Fresh {
        entries,
        sampled: SAMPLED,
    }
}

fn branch_not_known(applicability: &PrApplicability) -> &GitFailure {
    match applicability {
        PrApplicability::Unknown(GhUnknown::BranchNotKnown(failure)) => failure,
        other => panic!("Unknown with the listing's reason, got {other:?}"),
    }
}

#[test]
fn a_listed_branch_is_asked_and_only_positive_evidence_makes_a_row_inapplicable() {
    let main = || entry(PROJ, Some("main"), false);

    let on_branch = reconciled(
        fresh(vec![main(), entry(PROJ_FIX, Some("fix"), false)]),
        false,
    );
    assert_eq!(
        pr_applicability(fix_row(&on_branch)),
        PrApplicability::Ask(branch("fix"))
    );

    let detached = reconciled(fresh(vec![main(), entry(PROJ_FIX, None, false)]), false);
    assert_eq!(
        pr_applicability(fix_row(&detached)),
        PrApplicability::Inapplicable(PrInapplicable::Detached)
    );

    let bare = reconciled(fresh(vec![main(), entry(PROJ_FIX, None, true)]), false);
    assert_eq!(fix_row(&bare).tree, TreeKind::Bare);
    assert_eq!(
        pr_applicability(fix_row(&bare)),
        PrApplicability::Inapplicable(PrInapplicable::BareRepository)
    );
}

#[test]
fn a_disputed_row_reads_unknown_with_the_listings_reason_even_with_a_branch() {
    let disputed = reconciled(
        fresh(vec![
            entry(PROJ, Some("main"), false),
            entry(PROJ_FIX, Some("fix"), false),
            entry(PROJ_FIX, None, true),
        ]),
        true,
    );
    assert!(matches!(fix_row(&disputed).tree, TreeKind::Disputed(_)));
    assert_eq!(
        branch_not_known(&pr_applicability(fix_row(&disputed))).found,
        "the listing names it twice, differently"
    );
}

#[test]
fn a_card_proven_row_of_a_failed_listing_is_unknown_never_detached() {
    // The `crypts_and_chambers.rs:430-458` fixture: no listing ever succeeded, and a Raised
    // Card's folder resolved to the worktree.
    let never = reconciled(
        Listing::Never {
            failed: failure("exit 128: fatal: not a git repository"),
        },
        true,
    );
    let row = fix_row(&never);
    assert_eq!(row.listing, ListingProvenance::Resolved);
    assert_eq!(row.branch, None);
    let applicability = pr_applicability(row);
    assert_eq!(
        branch_not_known(&applicability).found,
        "neither: the row is not in the listing"
    );
}

#[test]
fn a_row_missing_from_a_stale_listing_is_unknown_never_detached() {
    let stale = reconciled(
        Listing::Stale {
            last: vec![entry(PROJ, Some("main"), false)],
            last_sampled: SAMPLED,
            failed: failure("timed out after 2000 ms"),
        },
        true,
    );
    let row = fix_row(&stale);
    assert_eq!(row.branch, None);
    assert!(!matches!(
        pr_applicability(row),
        PrApplicability::Inapplicable(_) | PrApplicability::Ask(_)
    ));
    branch_not_known(&pr_applicability(row));
}

#[test]
fn a_plain_folder_row_and_an_unasked_location_follow_their_own_evidence() {
    let plain = Chamber {
        id: ChamberId::new(path("/w/notes")),
        short: "notes".to_owned(),
        title: "notes".to_owned(),
        branch: None,
        main: false,
        tree: TreeKind::Working,
        folder: GitAnswer::known(FolderPresence::Present, SAMPLED),
        hidden: false,
        created: GitAnswer::NotApplicable(Inapplicable::PlainFolder),
        head: GitAnswer::NotApplicable(Inapplicable::PlainFolder),
        locked: GitAnswer::NotApplicable(Inapplicable::PlainFolder),
        prunable: GitAnswer::NotApplicable(Inapplicable::PlainFolder),
        listing: ListingProvenance::PlainFolder,
        location: GitAnswer::NotApplicable(Inapplicable::PlainFolder),
        upstream: GitAnswer::NotApplicable(Inapplicable::PlainFolder),
        facts: ChamberFacts::inapplicable(Inapplicable::PlainFolder),
        cards: Vec::new(),
        places: Vec::new(),
    };
    assert_eq!(
        pr_applicability(&plain),
        PrApplicability::Inapplicable(PrInapplicable::PlainFolder)
    );

    let unasked = Chamber {
        listing: ListingProvenance::Resolved,
        location: GitAnswer::NotAsked,
        ..plain.clone()
    };
    assert_eq!(pr_applicability(&unasked), PrApplicability::NotAsked);

    // A branch fact with no branch cannot come out of `reconcile`; it is never read as detached.
    let contradictory = Chamber {
        listing: ListingProvenance::Fresh { sampled: SAMPLED },
        location: GitAnswer::known(Location::LocalOnly { tracks: None }, SAMPLED),
        ..plain
    };
    assert_eq!(
        branch_not_known(&pr_applicability(&contradictory)).found,
        "no branch with a branch fact"
    );
}

// ---------------------------------------------------------------------------------------------
// The `gh` lane's pure schedule (slice 6; R15, R23, R34, R44, R46), time as data.

const WALL: Timestamp = Timestamp::new(NOW);

fn at(millis: u64) -> ElapsedMillis {
    ElapsedMillis::new(millis)
}

/// A full commit id of one repeated hex digit.
fn commit(digit: char) -> Oid {
    match Oid::parse(&digit.to_string().repeat(40)) {
        Some(oid) => oid,
        None => panic!("a full id of {digit}"),
    }
}

fn answer_key(chamber: &str, local: &str) -> AnswerKey {
    AnswerKey {
        crypt: CryptId::new(path(PROJ)),
        chamber: ChamberId::new(path(chamber)),
        branch: branch(local),
    }
}

/// Tips: the local `HEAD` and one `origin` remote-tracking tip, each seen or not.
fn tips(local: Option<char>, remote: Option<char>) -> TipFingerprint {
    TipFingerprint {
        local: local.map_or(Observed::Unobserved, |digit| Observed::Seen(commit(digit))),
        remote_tracking: remote.map_or(Observed::Unobserved, |digit| {
            Observed::Seen(vec![(RemoteName::new("origin".to_owned()), commit(digit))])
        }),
    }
}

/// One project's ask: (worktree, local branch, tips, epoch) in priority order.
fn gh_ask(branches: &[(&str, &str, TipFingerprint, u64)]) -> GhAsk {
    GhAsk {
        repos: vec![RepoAsk {
            crypt: CryptId::new(path(PROJ)),
            branches: branches
                .iter()
                .map(|(chamber, local, tips, epoch)| BranchAsk {
                    chamber: ChamberId::new(path(chamber)),
                    branch: branch(local),
                    tips: tips.clone(),
                    epoch: BranchEpoch::new(*epoch),
                })
                .collect(),
        }],
    }
}

fn pushes(owner: &str, name: &str, pushed: &str) -> ResolvedPush {
    ResolvedPush {
        remote: remote("origin"),
        pushed_branch: branch(pushed),
        repo: repo(owner, name),
    }
}

/// The answered round a call produced: every branch "no PR", with `rate` when given.
fn no_pr_round(call: &RepoCall, now: ElapsedMillis, rate: Option<RateReading>) -> GhRound {
    GhRound {
        answers: call
            .branches
            .iter()
            .map(|(key, _, _, epoch)| {
                (
                    key.clone(),
                    *epoch,
                    PrAnswer::Known {
                        value: PrFacts::NoPullRequest,
                        learned: now,
                    },
                )
            })
            .collect(),
        rate,
    }
}

/// The one key a resolution step names.
fn expect_resolve(step: GhStep) -> AnswerKey {
    match step {
        GhStep::Resolve(keys) if keys.len() == 1 => keys.into_iter().next().unwrap_or_else(|| {
            panic!("one key");
        }),
        other => panic!("a resolution of one key, got {other:?}"),
    }
}

/// Reports one resolution and ends the step, as the driver does when its step names one key.
fn resolve_one(
    schedule: &mut GhSchedule,
    key: &AnswerKey,
    resolved: Result<ResolvedPush, GhUnknown>,
    now: ElapsedMillis,
) -> Option<GhRound> {
    let round = schedule.on_resolved(key, resolved, now);
    schedule.resolutions_ended();
    round
}

fn expect_call(step: GhStep) -> RepoCall {
    match step {
        GhStep::Call(call) => call,
        other => panic!("a gh call, got {other:?}"),
    }
}

/// Drives one complete refresh of the asked branches from `now`: every resolution with
/// `resolve`, then one call answered "no PR" (a gap after the previous call). Returns the call
/// and the instant it was answered.
fn refresh(
    schedule: &mut GhSchedule,
    mut now: u64,
    resolve: impl Fn(&AnswerKey) -> ResolvedPush,
) -> (RepoCall, u64) {
    loop {
        match schedule.next_call(at(now), WALL) {
            GhStep::Resolve(keys) => {
                for key in keys {
                    let resolved = resolve(&key);
                    assert_eq!(schedule.on_resolved(&key, Ok(resolved), at(now)), None);
                }
                schedule.resolutions_ended();
            }
            GhStep::Call(call) => {
                let round = no_pr_round(&call, at(now), None);
                schedule.answered(call.clone(), &round, at(now));
                return (call, now);
            }
            GhStep::WaitUntil(until) => now = until.as_u64(),
            GhStep::Idle => panic!("a refresh must reach its call"),
        }
    }
}

fn common(_: &AnswerKey) -> ResolvedPush {
    pushes("common", "project", "a")
}

#[test]
fn a_newly_asked_branch_is_resolved_at_once_and_called_in_the_next_step() {
    let mut schedule = GhSchedule::new();
    assert_eq!(schedule.next_call(at(0), WALL), GhStep::Idle);
    schedule.on_ask(gh_ask(&[(PROJ_FIX, "a", tips(Some('1'), Some('1')), 1)]));
    let key = expect_resolve(schedule.next_call(at(0), WALL));
    assert_eq!(key, answer_key(PROJ_FIX, "a"));
    // One step in flight: nothing else starts before it finishes.
    assert_eq!(schedule.next_call(at(5_000), WALL), GhStep::Idle);
    assert_eq!(
        resolve_one(
            &mut schedule,
            &key,
            Ok(pushes("common", "project", "a")),
            at(10)
        ),
        None
    );
    // A resolution is local git: the first call follows with no gap.
    let call = expect_call(schedule.next_call(at(10), WALL));
    assert_eq!(call.repo, repo("common", "project"));
    assert_eq!(
        call.branches,
        vec![(
            answer_key(PROJ_FIX, "a"),
            branch("a"),
            tips(Some('1'), Some('1')),
            BranchEpoch::new(1)
        )]
    );
    assert_eq!(schedule.next_call(at(1_500), WALL), GhStep::Idle);
}

#[test]
fn the_whole_ask_is_resolved_in_one_step_and_only_gh_calls_wait_a_gap() {
    let mut schedule = GhSchedule::new();
    schedule.on_ask(gh_ask(&[
        (PROJ_FIX, "a", tips(Some('1'), None), 1),
        (PROJ, "main", tips(Some('2'), None), 2),
        ("/w/proj-b", "b", tips(Some('3'), None), 3),
    ]));
    let GhStep::Resolve(keys) = schedule.next_call(at(0), WALL) else {
        panic!("a resolution step first");
    };
    assert_eq!(
        keys,
        vec![
            answer_key(PROJ_FIX, "a"),
            answer_key(PROJ, "main"),
            answer_key("/w/proj-b", "b")
        ],
        "every due branch, the drawn line's first"
    );
    // The driver's clock bound ended the step after two: the third is resolved next step.
    for key in &keys[..2] {
        let push = if key.branch == branch("main") {
            pushes("other", "repo", "main")
        } else {
            common(key)
        };
        assert_eq!(schedule.on_resolved(key, Ok(push), at(0)), None);
    }
    schedule.resolutions_ended();
    assert_eq!(
        schedule.next_call(at(0), WALL),
        GhStep::Resolve(vec![answer_key("/w/proj-b", "b")])
    );
    assert_eq!(
        schedule.on_resolved(&answer_key("/w/proj-b", "b"), Ok(common(&keys[0])), at(0)),
        None
    );
    schedule.resolutions_ended();
    let first = expect_call(schedule.next_call(at(0), WALL));
    schedule.answered(first.clone(), &no_pr_round(&first, at(0), None), at(0));
    assert_eq!(first.repo, repo("common", "project"));
    assert_eq!(first.branches.len(), 2, "a and b share one call");
    // The second repository's call waits for the gap after the first call's start, and its
    // branch is resolved again then, immediately before that call (F-3: no resolution is kept
    // across a wait).
    assert_eq!(
        schedule.next_call(at(999), WALL),
        GhStep::WaitUntil(at(1_000))
    );
    let main = expect_resolve(schedule.next_call(at(1_000), WALL));
    assert_eq!(main, answer_key(PROJ, "main"));
    assert_eq!(
        resolve_one(
            &mut schedule,
            &main,
            Ok(pushes("other", "repo", "main")),
            at(1_000)
        ),
        None
    );
    let second = expect_call(schedule.next_call(at(1_000), WALL));
    assert_eq!(second.repo, repo("other", "repo"));
}

#[test]
fn an_answer_stands_for_its_ttl_and_every_refresh_resolves_again_before_calling() {
    let mut schedule = GhSchedule::new();
    schedule.on_ask(gh_ask(&[(PROJ_FIX, "a", tips(Some('1'), None), 1)]));
    let (_, answered) = refresh(&mut schedule, 0, common);
    let expires = answered + GH_TTL_MILLIS;
    assert_eq!(
        schedule.next_call(at(answered + 1_000), WALL),
        GhStep::WaitUntil(at(expires))
    );
    assert_eq!(
        schedule.next_call(at(expires - 1), WALL),
        GhStep::WaitUntil(at(expires))
    );
    // The refresh starts with git, never straight at gh.
    assert_eq!(
        expect_resolve(schedule.next_call(at(expires), WALL)),
        answer_key(PROJ_FIX, "a")
    );
}

#[test]
fn a_failed_resolution_is_the_answer_a_known_one_included_and_no_call_names_it() {
    let mut schedule = GhSchedule::new();
    schedule.on_ask(gh_ask(&[(PROJ_FIX, "a", tips(Some('1'), None), 4)]));
    let (_, answered) = refresh(&mut schedule, 0, common);
    let expires = answered + GH_TTL_MILLIS;
    let key = expect_resolve(schedule.next_call(at(expires), WALL));
    let round = resolve_one(
        &mut schedule,
        &key,
        Err(GhUnknown::PushUnresolved),
        at(expires + 5),
    );
    assert_eq!(
        round,
        Some(GhRound {
            answers: vec![(
                answer_key(PROJ_FIX, "a"),
                BranchEpoch::new(4),
                PrAnswer::Unknown(GhUnknown::PushUnresolved)
            )],
            rate: None,
        })
    );
    // No call follows for it; the failure is refreshed on the same schedule, by git again.
    assert_eq!(
        schedule.next_call(at(expires + 2_000), WALL),
        GhStep::WaitUntil(at(expires + 5 + GH_TTL_MILLIS))
    );
    let again = expect_resolve(schedule.next_call(at(expires + 5 + GH_TTL_MILLIS), WALL));
    assert_eq!(again, key);
}

#[test]
fn a_seen_tip_change_is_due_at_once_and_an_unobserved_part_is_no_evidence() {
    for (then, now, due) in [
        (tips(Some('1'), Some('2')), tips(Some('3'), Some('2')), true),
        (tips(Some('1'), Some('2')), tips(Some('1'), Some('3')), true),
        (
            tips(Some('1'), Some('2')),
            tips(Some('1'), Some('2')),
            false,
        ),
        (tips(Some('1'), Some('2')), tips(None, Some('2')), false),
        (tips(None, Some('2')), tips(Some('1'), Some('2')), false),
        (tips(Some('1'), None), tips(Some('1'), Some('9')), false),
    ] {
        let mut schedule = GhSchedule::new();
        schedule.on_ask(gh_ask(&[(PROJ_FIX, "a", then.clone(), 1)]));
        let (_, answered) = refresh(&mut schedule, 0, common);
        schedule.on_ask(gh_ask(&[(PROJ_FIX, "a", now.clone(), 1)]));
        let step = schedule.next_call(at(answered + 1_000), WALL);
        if due {
            assert_eq!(
                step,
                GhStep::Resolve(vec![answer_key(PROJ_FIX, "a")]),
                "{then:?} → {now:?}"
            );
        } else {
            assert_eq!(
                step,
                GhStep::WaitUntil(at(answered + GH_TTL_MILLIS)),
                "{then:?} → {now:?}"
            );
        }
    }
}

#[test]
fn an_ask_under_a_newer_epoch_makes_the_cached_answer_due_at_once() {
    let mut schedule = GhSchedule::new();
    let same = tips(Some('1'), Some('1'));
    schedule.on_ask(gh_ask(&[(PROJ_FIX, "a", same.clone(), 1)]));
    let (_, answered) = refresh(&mut schedule, 0, common);
    schedule.on_ask(gh_ask(&[(PROJ_FIX, "a", same.clone(), 1)]));
    assert_eq!(
        schedule.next_call(at(answered + 1_000), WALL),
        GhStep::WaitUntil(at(answered + GH_TTL_MILLIS))
    );
    schedule.on_ask(gh_ask(&[(PROJ_FIX, "a", same, 3)]));
    assert_eq!(
        schedule.next_call(at(answered + 1_000), WALL),
        GhStep::Resolve(vec![answer_key(PROJ_FIX, "a")])
    );
}

#[test]
fn a_resolution_waiting_for_its_call_is_dropped_when_the_epoch_moves() {
    let mut schedule = GhSchedule::new();
    let same = tips(Some('1'), None);
    schedule.on_ask(gh_ask(&[(PROJ_FIX, "a", same.clone(), 1)]));
    let key = expect_resolve(schedule.next_call(at(0), WALL));
    assert_eq!(
        resolve_one(&mut schedule, &key, Ok(common(&key)), at(0)),
        None
    );
    schedule.on_ask(gh_ask(&[(PROJ_FIX, "a", same, 2)]));
    // The worktree was seen on another branch and back: git is asked again before any call.
    assert_eq!(
        schedule.next_call(at(1_000), WALL),
        GhStep::Resolve(vec![answer_key(PROJ_FIX, "a")])
    );
}

#[test]
fn the_latest_ask_wins_over_older_ones_and_a_newly_drawn_branch_is_asked_at_once() {
    let mut schedule = GhSchedule::new();
    schedule.on_ask(gh_ask(&[(PROJ_FIX, "a", tips(Some('1'), None), 1)]));
    schedule.on_ask(gh_ask(&[(PROJ_FIX, "b", tips(Some('2'), None), 2)]));
    schedule.on_ask(gh_ask(&[(PROJ, "main", tips(Some('3'), None), 3)]));
    assert_eq!(
        schedule.next_call(at(0), WALL),
        GhStep::Resolve(vec![answer_key(PROJ, "main")])
    );
    let main = answer_key(PROJ, "main");
    assert_eq!(
        resolve_one(&mut schedule, &main, Ok(pushes("o", "p", "main")), at(0)),
        None
    );
    let call = expect_call(schedule.next_call(at(1_000), WALL));
    schedule.answered(
        call.clone(),
        &no_pr_round(&call, at(1_000), None),
        at(1_000),
    );
    assert_eq!(call.branches.len(), 1);
    // A second worktree row drawn beside it: asked at once (after the gap), not at the TTL.
    schedule.on_ask(gh_ask(&[
        (PROJ, "main", tips(Some('3'), None), 3),
        (PROJ_FIX, "b", tips(Some('2'), None), 2),
    ]));
    assert_eq!(
        schedule.next_call(at(2_000), WALL),
        GhStep::Resolve(vec![answer_key(PROJ_FIX, "b")])
    );
}

#[test]
fn branches_resolved_to_one_repository_share_one_call_and_another_repository_its_own() {
    let mut schedule = GhSchedule::new();
    schedule.on_ask(gh_ask(&[
        (PROJ_FIX, "a", tips(Some('1'), None), 1),
        (PROJ, "main", tips(Some('2'), None), 2),
        ("/w/proj-b", "b", tips(Some('3'), None), 3),
    ]));
    let mut now = 0;
    let mut calls = Vec::new();
    while calls.len() < 2 {
        match schedule.next_call(at(now), WALL) {
            GhStep::Resolve(keys) => {
                for key in keys {
                    let push = if key.branch == branch("b") {
                        pushes("contributor", "fork", "b")
                    } else {
                        pushes("common", "project", key.branch.as_str())
                    };
                    assert_eq!(schedule.on_resolved(&key, Ok(push), at(now)), None);
                }
                schedule.resolutions_ended();
            }
            GhStep::Call(call) => {
                schedule.answered(call.clone(), &no_pr_round(&call, at(now), None), at(now));
                calls.push(call);
            }
            GhStep::WaitUntil(until) => now = until.as_u64(),
            GhStep::Idle => panic!("both calls must come"),
        }
    }
    let names = |call: &RepoCall| -> Vec<String> {
        call.branches
            .iter()
            .map(|(key, _, _, _)| key.branch.as_str().to_owned())
            .collect()
    };
    assert_eq!(calls[0].repo, repo("common", "project"));
    assert_eq!(names(&calls[0]), vec!["a", "main"]);
    assert_eq!(calls[1].repo, repo("contributor", "fork"));
    assert_eq!(names(&calls[1]), vec!["b"]);
}

#[test]
fn a_refresh_resolving_to_another_repository_calls_that_one() {
    let mut schedule = GhSchedule::new();
    schedule.on_ask(gh_ask(&[(PROJ_FIX, "a", tips(Some('1'), None), 1)]));
    let (first, answered) = refresh(&mut schedule, 0, common);
    assert_eq!(first.repo, repo("common", "project"));
    let (second, _) = refresh(&mut schedule, answered + GH_TTL_MILLIS, |_| {
        pushes("contributor", "fork", "a")
    });
    assert_eq!(second.repo, repo("contributor", "fork"));
    assert_eq!(second.branches[0].0, answer_key(PROJ_FIX, "a"));
}

#[test]
fn a_result_for_a_superseded_fingerprint_is_kept_under_its_own_and_due_again() {
    let mut schedule = GhSchedule::new();
    let old = tips(Some('1'), Some('1'));
    let new = tips(Some('1'), Some('2'));
    schedule.on_ask(gh_ask(&[(PROJ_FIX, "a", old.clone(), 1)]));
    let key = expect_resolve(schedule.next_call(at(0), WALL));
    assert_eq!(
        resolve_one(&mut schedule, &key, Ok(common(&key)), at(0)),
        None
    );
    let call = expect_call(schedule.next_call(at(1_000), WALL));
    assert_eq!(call.branches[0].2, old);
    // While the call is out, the remote-tracking tip moves.
    schedule.on_ask(gh_ask(&[(PROJ_FIX, "a", new, 1)]));
    let round = no_pr_round(&call, at(1_500), None);
    schedule.answered(call, &round, at(1_500));
    assert_eq!(round.answers[0].0, answer_key(PROJ_FIX, "a"));
    assert_eq!(
        schedule.next_call(at(2_000), WALL),
        GhStep::Resolve(vec![answer_key(PROJ_FIX, "a")])
    );
}

#[test]
fn below_the_rate_floor_nothing_is_resolved_or_called_before_the_reset_and_git_is_asked_again() {
    let mut schedule = GhSchedule::new();
    schedule.on_ask(gh_ask(&[(PROJ_FIX, "a", tips(Some('1'), None), 1)]));
    let key = expect_resolve(schedule.next_call(at(0), WALL));
    assert_eq!(
        resolve_one(&mut schedule, &key, Ok(common(&key)), at(0)),
        None
    );
    let call = expect_call(schedule.next_call(at(0), WALL));
    let reset_at = Timestamp::new(NOW + 600_000);
    let rate = RateReading {
        host: GithubHost::github_com(),
        at: at(1_000),
        cost: 2,
        remaining: GH_RATE_FLOOR - 1,
        limit: 5_000,
        reset_at,
    };
    schedule.answered(
        call.clone(),
        &no_pr_round(&call, at(1_000), Some(rate)),
        at(1_000),
    );
    // A tip change makes it due; nothing starts — not even git — before the reset.
    schedule.on_ask(gh_ask(&[(PROJ_FIX, "a", tips(Some('2'), None), 1)]));
    let wall = Timestamp::new(NOW + 1_000);
    assert_eq!(
        schedule.next_call(at(2_000), wall),
        GhStep::WaitUntil(at(2_000 + 599_000))
    );
    // At the reset, git is asked first, and the call goes where git says now.
    let key = expect_resolve(schedule.next_call(at(601_000), reset_at));
    assert_eq!(
        resolve_one(
            &mut schedule,
            &key,
            Ok(pushes("moved", "elsewhere", "a")),
            at(601_000)
        ),
        None
    );
    let after = expect_call(schedule.next_call(at(601_000), reset_at));
    assert_eq!(after.repo, repo("moved", "elsewhere"));
    assert_eq!(after.branches[0].0, answer_key(PROJ_FIX, "a"));
}

#[test]
fn a_sibling_resolved_before_a_low_rate_answer_is_resolved_again_at_the_reset() {
    let mut schedule = GhSchedule::new();
    schedule.on_ask(gh_ask(&[
        (PROJ_FIX, "a", tips(Some('1'), None), 1),
        (PROJ, "main", tips(Some('2'), None), 2),
    ]));
    let GhStep::Resolve(keys) = schedule.next_call(at(0), WALL) else {
        panic!("a resolution step first");
    };
    for key in &keys {
        let push = if key.branch == branch("main") {
            pushes("other", "repo", "main")
        } else {
            common(key)
        };
        assert_eq!(schedule.on_resolved(key, Ok(push), at(0)), None);
    }
    schedule.resolutions_ended();
    let first = expect_call(schedule.next_call(at(0), WALL));
    assert_eq!(first.repo, repo("common", "project"));
    let reset_at = Timestamp::new(NOW + 600_000);
    let low = RateReading {
        host: GithubHost::github_com(),
        at: at(0),
        cost: 1,
        remaining: 0,
        limit: 5_000,
        reset_at,
    };
    schedule.answered(first.clone(), &no_pr_round(&first, at(0), Some(low)), at(0));
    assert_eq!(
        schedule.next_call(at(5_000), WALL),
        GhStep::WaitUntil(at(5_000 + 600_000)),
        "main's call waits for the reset"
    );
    // At the reset `a`'s TTL has ended too: both are resolved again, main's resolution from
    // before the suspension never reused.
    assert_eq!(
        schedule.next_call(at(605_000), reset_at),
        GhStep::Resolve(vec![answer_key(PROJ_FIX, "a"), answer_key(PROJ, "main")]),
        "main's resolution from before the suspension is not reused"
    );
}

#[test]
fn a_rate_limited_refusal_naming_its_reset_suspends_until_then() {
    let mut schedule = GhSchedule::new();
    schedule.on_ask(gh_ask(&[(PROJ_FIX, "a", tips(Some('1'), None), 1)]));
    let key = expect_resolve(schedule.next_call(at(0), WALL));
    assert_eq!(
        resolve_one(&mut schedule, &key, Ok(common(&key)), at(0)),
        None
    );
    let call = expect_call(schedule.next_call(at(0), WALL));
    let reset_at = Timestamp::new(NOW + 300_000);
    let refused = GhRound::of_call(
        &call,
        &agentlemancer_core::github::GhCall::Unknown(GhUnknown::RateLimited {
            resume_at: Some(reset_at),
        }),
        at(0),
    );
    assert_eq!(refused.rate, None, "no reading is invented");
    schedule.answered(call, &refused, at(0));
    schedule.on_ask(gh_ask(&[(PROJ_FIX, "a", tips(Some('2'), None), 1)]));
    assert_eq!(
        schedule.next_call(at(1_000), WALL),
        GhStep::WaitUntil(at(1_000 + 300_000)),
        "a tip change before the reset starts nothing"
    );
    assert_eq!(
        schedule.next_call(at(301_000), reset_at),
        GhStep::Resolve(vec![answer_key(PROJ_FIX, "a")])
    );

    // The control: a refusal naming no reset sets no deadline; the tip change asks again.
    let mut schedule = GhSchedule::new();
    schedule.on_ask(gh_ask(&[(PROJ_FIX, "a", tips(Some('1'), None), 1)]));
    let (call, answered) = refresh(&mut schedule, 0, common);
    let refused = GhRound::of_call(
        &call,
        &agentlemancer_core::github::GhCall::Unknown(GhUnknown::RateLimited { resume_at: None }),
        at(answered),
    );
    schedule.answered(call, &refused, at(answered));
    schedule.on_ask(gh_ask(&[(PROJ_FIX, "a", tips(Some('2'), None), 1)]));
    assert_eq!(
        schedule.next_call(at(answered + 1_000), WALL),
        GhStep::Resolve(vec![answer_key(PROJ_FIX, "a")])
    );
}

/// `ADR-0048`: a rate suspension holds only its own host's branches — neither resolved nor
/// called before its reset — while another host's are resolved and called on.
#[test]
fn a_suspended_hosts_branch_waits_for_its_reset_while_another_hosts_branch_is_called() {
    let mut schedule = GhSchedule::new();
    schedule.on_ask(gh_ask(&[
        (PROJ_FIX, "a", tips(Some('1'), None), 1),
        (PROJ, "main", tips(Some('2'), None), 2),
    ]));
    // `a` pushes to common/project on the Enterprise host, `main` to common/project on
    // github.com: two repositories, two calls.
    let push = |key: &AnswerKey| {
        if key.branch == branch("a") {
            ResolvedPush {
                repo: ghe_repo("common", "project"),
                ..pushes("common", "project", "a")
            }
        } else {
            pushes("common", "project", "main")
        }
    };
    let GhStep::Resolve(keys) = schedule.next_call(at(0), WALL) else {
        panic!("a resolution step first");
    };
    for key in &keys {
        assert_eq!(schedule.on_resolved(key, Ok(push(key)), at(0)), None);
    }
    schedule.resolutions_ended();
    let enterprise = expect_call(schedule.next_call(at(0), WALL));
    assert_eq!(enterprise.repo, ghe_repo("common", "project"));
    assert_eq!(enterprise.branches.len(), 1, "{enterprise:?}");
    let reset_at = Timestamp::new(NOW + 600_000);
    let low = RateReading {
        host: ghe(),
        at: at(0),
        cost: 1,
        remaining: 0,
        limit: 5_000,
        reset_at,
    };
    schedule.answered(
        enterprise.clone(),
        &no_pr_round(&enterprise, at(0), Some(low)),
        at(0),
    );
    let dotcom = expect_call(schedule.next_call(at(1_000), WALL));
    assert_eq!(
        dotcom.repo,
        repo("common", "project"),
        "github.com is not suspended"
    );
    schedule.answered(
        dotcom.clone(),
        &no_pr_round(&dotcom, at(1_000), None),
        at(1_000),
    );

    // Both tips move: only github.com's branch is resolved and called.
    schedule.on_ask(gh_ask(&[
        (PROJ_FIX, "a", tips(Some('3'), None), 1),
        (PROJ, "main", tips(Some('4'), None), 2),
    ]));
    let wall = Timestamp::new(NOW + 2_000);
    assert_eq!(
        schedule.next_call(at(2_000), wall),
        GhStep::Resolve(vec![answer_key(PROJ, "main")]),
        "the suspended host's branch is not even resolved"
    );
    assert_eq!(
        schedule.on_resolved(
            &answer_key(PROJ, "main"),
            Ok(push(&answer_key(PROJ, "main"))),
            at(2_000)
        ),
        None
    );
    schedule.resolutions_ended();
    let again = expect_call(schedule.next_call(at(2_000), wall));
    assert_eq!(again.repo, repo("common", "project"));
    schedule.answered(
        again.clone(),
        &no_pr_round(&again, at(2_000), None),
        at(2_000),
    );
    // With only the held branch asked, the lane wakes at its host's reset.
    schedule.on_ask(gh_ask(&[(PROJ_FIX, "a", tips(Some('3'), None), 1)]));
    assert_eq!(
        schedule.next_call(at(3_000), Timestamp::new(NOW + 3_000)),
        GhStep::WaitUntil(at(3_000 + 597_000)),
        "the held branch wakes the lane at its host's reset"
    );
    assert_eq!(
        schedule.next_call(at(600_000), reset_at),
        GhStep::Resolve(vec![answer_key(PROJ_FIX, "a")]),
        "at the reset it is resolved afresh"
    );
}

#[test]
fn thirty_two_branches_share_one_call_and_the_thirty_third_waits_for_the_next() {
    for count in [31_usize, 32, 33] {
        let names: Vec<String> = (0..count).map(|index| format!("b{index:02}")).collect();
        let mut schedule = GhSchedule::new();
        let asked: Vec<(&str, &str, TipFingerprint, u64)> = names
            .iter()
            .map(|name| (PROJ_FIX, name.as_str(), tips(Some('1'), None), 1))
            .collect();
        schedule.on_ask(gh_ask(&asked));
        let mut now = 0;
        let mut calls: Vec<(u64, Vec<String>)> = Vec::new();
        while calls.iter().map(|(_, names)| names.len()).sum::<usize>() < count {
            match schedule.next_call(at(now), WALL) {
                GhStep::Resolve(keys) => {
                    assert!(
                        keys.len() <= GH_BRANCHES_PER_CALL,
                        "{count}: {}",
                        keys.len()
                    );
                    for key in keys {
                        let push = pushes("common", "project", key.branch.as_str());
                        assert_eq!(schedule.on_resolved(&key, Ok(push), at(now)), None);
                    }
                    schedule.resolutions_ended();
                }
                GhStep::Call(call) => {
                    schedule.answered(call.clone(), &no_pr_round(&call, at(now), None), at(now));
                    calls.push((
                        now,
                        call.branches
                            .iter()
                            .map(|(key, _, _, _)| key.branch.as_str().to_owned())
                            .collect(),
                    ));
                }
                GhStep::WaitUntil(until) => now = until.as_u64(),
                GhStep::Idle => panic!("{count}: every branch must be called"),
            }
        }
        let sizes: Vec<usize> = calls.iter().map(|(_, names)| names.len()).collect();
        let expected: Vec<usize> = if count > GH_BRANCHES_PER_CALL {
            vec![GH_BRANCHES_PER_CALL, count - GH_BRANCHES_PER_CALL]
        } else {
            vec![count]
        };
        assert_eq!(sizes, expected, "{count} branches");
        let mut called: Vec<String> = calls.iter().flat_map(|(_, names)| names.clone()).collect();
        called.sort();
        assert_eq!(called, names, "{count}: none lost, none twice");
        if let [(first, _), (second, _)] = calls.as_slice() {
            assert!(second - first >= GH_CALL_GAP_MILLIS, "{count}: the gap");
        }
    }
}

// ---------------------------------------------------------------------------------------------
// R14 (Arc 17): a refresh carries its repository's half-stale branches.

/// The local branch names a call names, in its order.
fn called_names(call: &RepoCall) -> Vec<String> {
    call.branches
        .iter()
        .map(|(key, _, _, _)| key.branch.as_str().to_owned())
        .collect()
}

#[test]
fn a_newly_visible_branch_is_asked_at_once_and_alone_while_its_sibling_is_young() {
    let mut schedule = GhSchedule::new();
    schedule.on_ask(gh_ask(&[(PROJ_FIX, "a", tips(Some('1'), None), 1)]));
    let (_, answered) = refresh(&mut schedule, 0, common);
    assert_eq!(answered, 0);
    // One second later `b` becomes visible beside `a`, whose answer is 1 s old.
    schedule.on_ask(gh_ask(&[
        (PROJ_FIX, "a", tips(Some('1'), None), 1),
        (PROJ_FIX, "b", tips(Some('2'), None), 1),
    ]));
    assert_eq!(
        schedule.next_call(at(1_000), WALL),
        GhStep::Resolve(vec![answer_key(PROJ_FIX, "b")]),
        "asked at once, without its young sibling"
    );
    // Nothing reported: the step ends and the refresh resolves again.
    schedule.resolutions_ended();
    let (call, _) = refresh(&mut schedule, 1_000, common);
    assert_eq!(called_names(&call), ["b"]);
}

#[test]
fn a_refresh_carries_a_sibling_at_least_half_the_ttl_old_and_leaves_a_younger_one() {
    let mut schedule = GhSchedule::new();
    schedule.on_ask(gh_ask(&[
        (PROJ_FIX, "a", tips(Some('1'), None), 1),
        (PROJ_FIX, "b", tips(Some('2'), None), 1),
    ]));
    let (first, _) = refresh(&mut schedule, 0, common);
    assert_eq!(called_names(&first), ["a", "b"]);
    // `c` becomes visible at 20 s; `a` and `b` are 20 s old: younger than half the TTL.
    schedule.on_ask(gh_ask(&[
        (PROJ_FIX, "a", tips(Some('1'), None), 1),
        (PROJ_FIX, "b", tips(Some('2'), None), 1),
        (PROJ_FIX, "c", tips(Some('3'), None), 1),
    ]));
    let (second, answered) = refresh(&mut schedule, 20_000, common);
    assert_eq!(
        (called_names(&second), answered),
        (vec!["c".to_owned()], 20_000)
    );
    // At 35 s `a`'s tip moves: it is due. `b` (35 s old) rides along; `c` (15 s) does not.
    schedule.on_ask(gh_ask(&[
        (PROJ_FIX, "a", tips(Some('4'), None), 1),
        (PROJ_FIX, "b", tips(Some('2'), None), 1),
        (PROJ_FIX, "c", tips(Some('3'), None), 1),
    ]));
    assert_eq!(
        schedule.next_call(at(35_000), WALL),
        GhStep::Resolve(vec![answer_key(PROJ_FIX, "a"), answer_key(PROJ_FIX, "b")]),
        "the due branch first, then the half-stale one; git asked for both before the call"
    );
    schedule.resolutions_ended();
    let (third, answered) = refresh(&mut schedule, 35_000, common);
    assert_eq!(called_names(&third), ["a", "b"]);
    // `c` keeps its own expiry; `a` and `b` now share theirs.
    assert_eq!(
        schedule.next_call(at(answered + 1_000), WALL),
        GhStep::WaitUntil(at(20_000 + GH_TTL_MILLIS))
    );
}

#[test]
fn a_half_stale_branch_of_another_project_is_not_carried() {
    let other = "/w/other";
    let ask = |a_tip: char| GhAsk {
        repos: vec![
            RepoAsk {
                crypt: CryptId::new(path(PROJ)),
                branches: vec![BranchAsk {
                    chamber: ChamberId::new(path(PROJ_FIX)),
                    branch: branch("a"),
                    tips: tips(Some(a_tip), None),
                    epoch: BranchEpoch::new(1),
                }],
            },
            RepoAsk {
                crypt: CryptId::new(path(other)),
                branches: vec![BranchAsk {
                    chamber: ChamberId::new(path(other)),
                    branch: branch("o"),
                    tips: tips(Some('9'), None),
                    epoch: BranchEpoch::new(2),
                }],
            },
        ],
    };
    let mut schedule = GhSchedule::new();
    schedule.on_ask(ask('1'));
    let (first, answered) = refresh(&mut schedule, 0, common);
    assert_eq!(
        (called_names(&first), answered),
        (vec!["a".to_owned(), "o".to_owned()], 0)
    );
    // At 40 s `a`'s tip moves; `o` is 40 s old but belongs to another project.
    schedule.on_ask(ask('2'));
    assert_eq!(
        schedule.next_call(at(40_000), WALL),
        GhStep::Resolve(vec![answer_key(PROJ_FIX, "a")])
    );
}

/// Step0-r2 F-7: with a strict `>`, two branches answered exactly 30 s apart would alternate
/// forever; with `>=` the first refresh after them carries both, and they stay together.
#[test]
fn two_branches_answered_exactly_thirty_seconds_apart_are_refreshed_together_from_the_second_minute_on()
 {
    let mut schedule = GhSchedule::new();
    let a = (PROJ_FIX, "a", tips(Some('1'), None), 1);
    let b = (PROJ_FIX, "b", tips(Some('2'), None), 1);
    schedule.on_ask(gh_ask(std::slice::from_ref(&a)));
    let (_, first) = refresh(&mut schedule, 0, common);
    assert_eq!(first, 0);
    // `a` scrolls away and `b` is drawn alone: `b` is answered exactly 30 s after `a`.
    schedule.on_ask(gh_ask(std::slice::from_ref(&b)));
    let (_, second) = refresh(&mut schedule, 30_000, common);
    assert_eq!(second, 30_000);
    schedule.on_ask(gh_ask(&[a, b]));
    assert_eq!(
        schedule.next_call(at(30_000), WALL),
        GhStep::WaitUntil(at(GH_TTL_MILLIS)),
        "nothing is due before `a`'s TTL"
    );
    // The second minute: `a` is due, and `b`, exactly half the TTL old, rides along.
    let (together, answered) = refresh(&mut schedule, GH_TTL_MILLIS, common);
    assert_eq!(
        (called_names(&together), answered),
        (vec!["a".to_owned(), "b".to_owned()], GH_TTL_MILLIS)
    );
    assert_eq!(
        schedule.next_call(at(answered + GH_TTL_MILLIS / 2), WALL),
        GhStep::WaitUntil(at(answered + GH_TTL_MILLIS)),
        "no call between: they now expire together"
    );
    let (again, _) = refresh(&mut schedule, answered + GH_TTL_MILLIS, common);
    assert_eq!(called_names(&again), ["a", "b"]);
}

#[test]
fn thirty_three_due_branches_take_two_calls_the_due_ones_first_and_a_half_stale_one_rides_the_second()
 {
    let mut schedule = GhSchedule::new();
    let stale = (PROJ_FIX, "s", tips(Some('5'), None), 1);
    schedule.on_ask(gh_ask(std::slice::from_ref(&stale)));
    let _ = refresh(&mut schedule, 0, common);
    let names: Vec<String> = (0..33).map(|index| format!("b{index:02}")).collect();
    let mut asked: Vec<(&str, &str, TipFingerprint, u64)> = vec![stale];
    asked.extend(
        names
            .iter()
            .map(|name| (PROJ_FIX, name.as_str(), tips(Some('1'), None), 1)),
    );
    schedule.on_ask(gh_ask(&asked));
    let (first, at_first) = refresh(&mut schedule, 40_000, common);
    assert_eq!(called_names(&first), names[..GH_BRANCHES_PER_CALL]);
    let (second, at_second) = refresh(&mut schedule, at_first, common);
    assert_eq!(called_names(&second), ["b32", "s"]);
    assert!(at_second - at_first >= GH_CALL_GAP_MILLIS, "the gap");
}

// ---------------------------------------------------------------------------------------------
// R46: the shell's facts follow the worktree's branch, drawn or not.

/// `PROJ` listed with its main checkout and `PROJ_FIX` on `fix_branch`.
fn listed_on(fix_branch: &str) -> Reconciled {
    reconciled(
        fresh(vec![
            entry(PROJ, Some("main"), false),
            entry(PROJ_FIX, Some(fix_branch), false),
        ]),
        false,
    )
}

fn known_round(key: &AnswerKey, epoch: BranchEpoch) -> GhRound {
    GhRound {
        answers: vec![(
            key.clone(),
            epoch,
            PrAnswer::Known {
                value: PrFacts::NoPullRequest,
                learned: at(7),
            },
        )],
        rate: None,
    }
}

#[test]
fn a_tick_showing_the_worktree_on_another_branch_drops_its_answer() {
    let mut epochs = BranchEpochs::new();
    let on_a = listed_on("a");
    epochs.observe(&on_a.derived);
    let epoch = epochs.map()[&ChamberId::new(path(PROJ_FIX))];
    let mut facts = GithubFacts::NONE;
    let key = answer_key(PROJ_FIX, "a");
    facts.accept(known_round(&key, epoch), &on_a.derived, epochs.map());
    assert!(facts.answers.contains_key(&key));
    // The same branch again: the epoch and the answer stand.
    epochs.observe(&on_a.derived);
    facts.observe(&on_a.derived, epochs.map());
    assert!(facts.answers.contains_key(&key));
    let on_b = listed_on("b");
    epochs.observe(&on_b.derived);
    facts.observe(&on_b.derived, epochs.map());
    assert!(!facts.answers.contains_key(&key));
}

#[test]
fn a_switch_away_and_back_renews_the_epoch_and_drops_the_old_answer() {
    let mut epochs = BranchEpochs::new();
    let on_a = listed_on("a");
    let on_b = listed_on("b");
    epochs.observe(&on_a.derived);
    let first = epochs.map()[&ChamberId::new(path(PROJ_FIX))];
    let mut facts = GithubFacts::NONE;
    let key = answer_key(PROJ_FIX, "a");
    facts.accept(known_round(&key, first), &on_a.derived, epochs.map());
    epochs.observe(&on_b.derived);
    epochs.observe(&on_a.derived);
    let again = epochs.map()[&ChamberId::new(path(PROJ_FIX))];
    assert!(again > first, "a → b → a gives a new epoch");
    // Only the last tick is seen by `observe` (the PR gate was closed in between): the epoch
    // alone drops the answer, though the listing shows `a` again.
    facts.observe(&on_a.derived, epochs.map());
    assert!(!facts.answers.contains_key(&key));
}

#[test]
fn an_answer_under_an_older_epoch_or_for_an_unlisted_branch_is_discarded_on_arrival() {
    let mut epochs = BranchEpochs::new();
    let on_a = listed_on("a");
    epochs.observe(&on_a.derived);
    let old = epochs.map()[&ChamberId::new(path(PROJ_FIX))];
    epochs.observe(&listed_on("b").derived);
    epochs.observe(&on_a.derived);
    let current = epochs.map()[&ChamberId::new(path(PROJ_FIX))];
    let mut facts = GithubFacts::NONE;
    let key = answer_key(PROJ_FIX, "a");
    facts.accept(known_round(&key, old), &on_a.derived, epochs.map());
    assert!(facts.answers.is_empty(), "an older epoch is discarded");
    let elsewhere = answer_key(PROJ_FIX, "b");
    facts.accept(
        known_round(&elsewhere, current),
        &on_a.derived,
        epochs.map(),
    );
    assert!(
        facts.answers.is_empty(),
        "a branch the worktree is not on is discarded"
    );
    facts.accept(known_round(&key, current), &on_a.derived, epochs.map());
    assert_eq!(
        facts.answers.len(),
        1,
        "the control: its own epoch and branch is kept"
    );
}
