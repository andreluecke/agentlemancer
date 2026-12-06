//! Arc 15 slice 1 (`ADR-0032`): every worktree fact against a real repository estate, the
//! guards that keep observation read-only, and each fact's honest Unknown.
//!
//! Hermetic and fast: real `git` only, inside a temp sandbox whose children get a cleared
//! environment (`git_fixture::GitSandbox`). Not `#[ignore]`d: no `WezTerm` is involved.
//!
//! Controlled runners stand in for git where a test needs one call to fail, time out, answer a
//! different version, or have the repository change under it between two calls. None sleeps.

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::ffi::{OsStr, OsString};
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

use agentlemancer_core::git_facts::{
    BaseSource, BranchFacts, BranchName, ChamberEntry, FolderPresence, GitAnswer, Inapplicable,
    MergeState, Oid, RefName, RemoteName,
};
use agentlemancer_core::github::{GhUnknown, GithubHost, GithubHosts, GithubRepo, ResolvedPush};
use agentlemancer_core::tick_schedule::ElapsedMillis;
use agentlemancer_e2e::git_fixture::{GitSandbox, WorktreeEstate, estate};
use agentlemancer_system::worktree_probe::{
    CallOutcome, ChamberFactReport, ChamberFactRequest, ChildEnv, GitCall, GitCallKind, GitRunner,
    LaneBudget, ProcessGitRunner, RefsReport, WorktreeProbe, created, folder_presence,
};

const AT: ElapsedMillis = ElapsedMillis::new(7);

/// `ADR-0032`'s leading options, spelled here rather than read from the module, so a guard
/// dropped from the module's constant fails this pin.
const EXPECTED_LEADING: [&str; 7] = [
    "--no-optional-locks",
    "--no-pager",
    "--no-replace-objects",
    "-c",
    "core.fsmonitor=false",
    "-c",
    "log.showSignature=false",
];

/// `ADR-0032`'s environment allowlist.
const EXPECTED_ALLOWLIST: [&str; 7] = [
    "PATH",
    "HOME",
    "XDG_CONFIG_HOME",
    "LANG",
    "LC_ALL",
    "LC_CTYPE",
    "TZ",
];

/// `ADR-0032`'s guard variables, each with its required value.
const EXPECTED_GUARDS: [(&str, &str); 5] = [
    ("GIT_NO_LAZY_FETCH", "1"),
    ("GIT_GRAFT_FILE", "/dev/null"),
    ("GIT_TRACE2", "0"),
    ("GIT_TRACE2_EVENT", "0"),
    ("GIT_TRACE2_PERF", "0"),
];

fn ok<T, E: std::fmt::Debug>(result: Result<T, E>, what: &str) -> T {
    match result {
        Ok(value) => value,
        Err(error) => panic!("{what}: {error:?}"),
    }
}

fn temp() -> tempfile::TempDir {
    ok(tempfile::tempdir(), "a temp dir")
}

fn built_estate(dir: &tempfile::TempDir) -> WorktreeEstate {
    ok(WorktreeEstate::build(dir.path()), "building the estate")
}

/// A probe whose git children read neither the installation's system config nor any global
/// config but the sandbox's own (slice7-r2 F-2), beside the production guards.
fn probe_with<R: GitRunner>(sandbox: &GitSandbox, runner: R) -> WorktreeProbe<R> {
    WorktreeProbe::new(runner, fixture_env(sandbox, sandbox.parent_env()))
}

/// Every probe of this suite runs with this: `parent` through the production allowlist and
/// guards, plus the sandbox's config guards.
fn fixture_env(sandbox: &GitSandbox, parent: Vec<(OsString, OsString)>) -> ChildEnv {
    ChildEnv::from_parent(parent).with_fixture_vars(sandbox.config_guards())
}

fn real(sandbox: &GitSandbox) -> WorktreeProbe<ProcessGitRunner> {
    probe_with(sandbox, ProcessGitRunner::on_path())
}

fn entries(refs: &RefsReport) -> &[ChamberEntry] {
    match &refs.listing {
        Ok(entries) => entries,
        Err(failure) => panic!("the listing must succeed: {failure:?}"),
    }
}

fn entry<'a>(refs: &'a RefsReport, path: &Path) -> &'a ChamberEntry {
    match entries(refs).iter().find(|entry| entry.path == path) {
        Some(entry) => entry,
        None => panic!("{} must be listed", path.display()),
    }
}

fn branches(refs: &RefsReport) -> &BTreeMap<BranchName, BranchFacts> {
    match refs.branches.value() {
        Some(branches) => branches,
        None => panic!("branches must be known: {:?}", refs.branches),
    }
}

fn branch<'a>(refs: &'a RefsReport, name: &str) -> &'a BranchFacts {
    match branches(refs).get(&BranchName::new(name.to_owned())) {
        Some(facts) => facts,
        None => panic!("branch {name} must be sampled"),
    }
}

/// The fact lane for the listed worktree at `path`, with the full call bound.
fn facts_at<R: GitRunner>(
    probe: &WorktreeProbe<R>,
    refs: &RefsReport,
    path: &Path,
) -> ChamberFactReport {
    let listed = entry(refs, path);
    probe.probe_chamber(
        &ChamberFactRequest {
            path,
            head: listed.head.as_ref(),
            branch: listed.branch.as_ref(),
            bare: listed.bare,
            refs,
        },
        LaneBudget::unbounded(),
        AT,
    )
}

fn known<T: Clone + std::fmt::Debug>(answer: &GitAnswer<T>, what: &str) -> T {
    match answer {
        GitAnswer::Known { value, .. } => value.clone(),
        other => panic!("{what} must be known, got {other:?}"),
    }
}

/// The `found` reason of an Unknown answer; panics on any other variant.
fn unknown_reason<T: std::fmt::Debug>(answer: &GitAnswer<T>, what: &str) -> String {
    match answer {
        GitAnswer::Unknown(failure) => format!("{}: {}", failure.expected, failure.found),
        other => panic!("{what} must be Unknown, got {other:?}"),
    }
}

fn rev(sandbox: &GitSandbox, cwd: &Path, name: &str) -> String {
    ok(sandbox.rev(cwd, name), name)
}

fn git(sandbox: &GitSandbox, cwd: &Path, args: &[&str]) -> String {
    ok(sandbox.git(cwd, args), &args.join(" "))
}

#[test]
fn the_listing_names_every_worktree_and_the_base_is_the_local_branch_origin_head_names() {
    let dir = temp();
    let estate = built_estate(&dir);
    let probe = real(&estate.sandbox);
    let refs = probe.probe_refs(&estate.repo, AT);

    let listed: BTreeSet<PathBuf> = entries(&refs)
        .iter()
        .map(|entry| entry.path.clone())
        .collect();
    let mut expected: BTreeSet<PathBuf> = estate::LINKED
        .iter()
        .map(|name| estate.worktree(name))
        .collect();
    expected.insert(estate.repo.clone());
    assert_eq!(
        listed, expected,
        "every worktree, the nested and the locked one included"
    );

    let locked = entry(&refs, &estate.worktree(estate::LOCKED));
    assert!(
        locked.locked && !locked.prunable,
        "a locked worktree is listed without prunable"
    );
    assert_eq!(
        folder_presence(&locked.path, AT),
        GitAnswer::known(FolderPresence::Gone, AT),
        "its deleted folder still reads gone"
    );
    assert_eq!(
        folder_presence(&estate.worktree(estate::NESTED), AT),
        GitAnswer::known(FolderPresence::Present, AT)
    );

    assert!(!known(&refs.shallow, "shallow"));
    let base = known(&refs.base, "base");
    assert_eq!(
        (base.name.as_str(), base.source),
        ("main", BaseSource::OriginHeadLocal)
    );
    assert_eq!(
        base.tip.as_str(),
        rev(&estate.sandbox, &estate.repo, "main")
    );
    assert_ne!(
        base.tip.as_str(),
        rev(&estate.sandbox, &estate.repo, "origin/main"),
        "local main is ahead of origin/main, and the local branch is the base"
    );

    assert_eq!(
        created(&estate.repo, true, AT),
        GitAnswer::NotApplicable(Inapplicable::MainCheckout)
    );
    // The admin directory `git worktree add` made for `empty` (git names it after the folder).
    let admin = estate.repo.join(".git/worktrees").join(estate::EMPTY);
    let expected = std::fs::metadata(&admin)
        .and_then(|metadata| metadata.created())
        .map(|born| {
            born.duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |since| {
                    i64::try_from(since.as_millis()).unwrap_or(i64::MAX)
                })
        });
    match (
        created(&estate.worktree(estate::EMPTY), false, AT),
        expected,
    ) {
        (GitAnswer::Known { value, .. }, Ok(millis)) => assert_eq!(value.as_millis(), millis),
        (GitAnswer::Unknown(failure), Err(_)) => assert!(failure.expected.contains("birth time")),
        (answer, expected) => panic!("the admin dir's btime {expected:?}, got {answer:?}"),
    }
}

#[test]
fn a_creation_time_comes_only_from_an_admin_directory() {
    let dir = temp();
    let root = ok(dir.path().canonicalize(), "canonical temp");
    let pointing_at_file = root.join("pointing-at-file");
    ok(std::fs::create_dir(&pointing_at_file), "dir");
    ok(std::fs::write(root.join("regular-file"), "x"), "file");
    ok(
        std::fs::write(pointing_at_file.join(".git"), "gitdir: ../regular-file\n"),
        ".git",
    );
    assert!(
        unknown_reason(&created(&pointing_at_file, false, AT), "a file target")
            .contains("not a directory")
    );

    let with_git_dir = root.join("with-git-dir");
    ok(
        std::fs::create_dir_all(with_git_dir.join(".git")),
        ".git dir",
    );
    unknown_reason(&created(&with_git_dir, false, AT), "a .git directory");

    let gone = root.join("gone");
    unknown_reason(&created(&gone, false, AT), "a gone worktree");
}

#[test]
fn each_branch_reads_its_merge_state_and_lines_against_the_base() {
    let dir = temp();
    let estate = built_estate(&dir);
    let probe = real(&estate.sandbox);
    let refs = probe.probe_refs(&estate.repo, AT);

    let merge = |name: &str| facts_at(&probe, &refs, &estate.worktree(name)).facts.merge;
    assert_eq!(known(&merge(estate::EMPTY), "empty"), MergeState::Empty);
    assert_eq!(known(&merge(estate::MERGED), "merged"), MergeState::Merged);
    assert_eq!(
        known(
            &merge(estate::SQUASHED),
            "squashed (landed only on local main)"
        ),
        MergeState::Landed { files: 1 }
    );
    assert_eq!(
        known(&merge(estate::PARTLY), "partly"),
        MergeState::PartlyLanded { landed: 1, of: 2 }
    );
    assert_eq!(
        known(&merge(estate::UNMERGED), "unmerged"),
        MergeState::Unmerged
    );
    assert!(unknown_reason(&merge(estate::EXPIRED), "expired").contains("no creation record"));
    assert!(
        unknown_reason(&merge(estate::BASE_ONLY), "base-only")
            .contains("no record of the branch's own work")
    );
    assert!(
        unknown_reason(&merge(estate::FORCED), "forced")
            .contains("newest own work is not in its tip")
    );

    let main = facts_at(&probe, &refs, &estate.repo);
    assert_eq!(
        main.facts.merge,
        GitAnswer::NotApplicable(Inapplicable::IsTheBase)
    );
    assert_eq!(
        main.facts.lines,
        GitAnswer::NotApplicable(Inapplicable::IsTheBase)
    );

    let lines = |name: &str| {
        known(
            &facts_at(&probe, &refs, &estate.worktree(name)).facts.lines,
            name,
        )
    };
    assert_eq!(
        lines(estate::UNMERGED),
        (1, 0),
        "lines from the local base's merge base"
    );
    assert_eq!(lines(estate::PARTLY), (2, 0));
    assert_eq!(lines(estate::MERGED), (0, 0));
}

#[test]
fn status_counts_upstream_pushed_and_ahead_behind_read_true() {
    let dir = temp();
    let estate = built_estate(&dir);
    let probe = real(&estate.sandbox);
    let refs = probe.probe_refs(&estate.repo, AT);

    let dirty = facts_at(&probe, &refs, &estate.worktree(estate::DIRTY)).facts;
    assert_eq!(
        (
            known(&dirty.changed, "changed"),
            known(&dirty.untracked, "untracked"),
            known(&dirty.conflicted, "conflicted")
        ),
        (1, 2, 0)
    );

    let tracker = branch(&refs, estate::TRACKER);
    assert_eq!(
        tracker.upstream.as_ref().map(RefName::as_str),
        Some("refs/remotes/origin/main")
    );
    assert!(
        tracker.pushed.is_empty(),
        "an upstream alone is never pushed"
    );

    let pushed = branch(&refs, estate::PUSHED);
    assert_eq!(pushed.pushed.len(), 1);
    assert_eq!(
        pushed
            .pushed
            .first()
            .map(|remote| (remote.remote.as_str(), known(&remote.ahead_behind, "track"))),
        Some(("origin", (1, 0))),
        "ahead/behind from the upstream's track"
    );
    let diverged = branch(&refs, estate::DIVERGED);
    assert_eq!(
        diverged
            .pushed
            .first()
            .map(|remote| (remote.remote.as_str(), known(&remote.ahead_behind, "track"))),
        Some(("origin", (1, 1))),
        "behind a remote that moved on, and ahead by its own commit"
    );
    let published = branch(&refs, estate::PUBLISHED);
    assert_eq!(
        published.pushed.first().map(|remote| &remote.ahead_behind),
        Some(&GitAnswer::NotAsked),
        "no upstream: the refs lane leaves ahead/behind to the fact lane"
    );
    let report = facts_at(&probe, &refs, &estate.worktree(estate::PUBLISHED));
    assert_eq!(
        report
            .ahead_behind
            .iter()
            .map(|(remote, answer)| (remote.as_str(), known(answer, "rev-list")))
            .collect::<Vec<_>>(),
        vec![("origin", (1, 0))]
    );
    assert!(!known(&report.in_base, "in_base"));
}

#[test]
fn a_conflicted_path_is_counted_apart_from_changed_and_untracked() {
    let dir = temp();
    let sandbox = ok(GitSandbox::new(dir.path()), "sandbox");
    let root = sandbox.root();
    let repo = root.join("conflicted");
    git(
        &sandbox,
        root,
        &["init", "--quiet", &repo.to_string_lossy()],
    );
    ok(
        sandbox.commit_file(&repo, "c.txt", "base\n", "base"),
        "base",
    );
    ok(
        sandbox.commit_file(&repo, "other.txt", "other\n", "other"),
        "other",
    );
    git(&sandbox, &repo, &["branch", "side"]);
    ok(
        sandbox.commit_file(&repo, "c.txt", "ours\n", "ours"),
        "ours",
    );
    git(&sandbox, &repo, &["checkout", "--quiet", "side"]);
    ok(
        sandbox.commit_file(&repo, "c.txt", "theirs\n", "theirs"),
        "theirs",
    );
    git(&sandbox, &repo, &["checkout", "--quiet", "main"]);
    let merge = ok(
        sandbox.git_output(&repo, &["merge", "--quiet", "side"]),
        "merge",
    );
    assert!(!merge.status.success(), "the merge conflicts");
    ok(
        sandbox.write(&repo.join("other.txt"), "changed\n"),
        "changed",
    );
    ok(sandbox.write(&repo.join("new.txt"), "new\n"), "untracked");

    let probe = real(&sandbox);
    let refs = probe.probe_refs(&repo, AT);
    let facts = facts_at(&probe, &refs, &repo).facts;
    assert_eq!(
        (
            known(&facts.changed, "changed"),
            known(&facts.untracked, "untracked"),
            known(&facts.conflicted, "conflicted")
        ),
        (1, 1, 1)
    );
}

#[test]
fn base_selection_falls_back_from_origin_head_to_main_to_master() {
    let dir = temp();
    let sandbox = ok(GitSandbox::new(dir.path()), "sandbox");
    let root = sandbox.root();
    let probe = real(&sandbox);
    let base_of = |repo: &Path| probe.probe_refs(repo, AT).base;

    let remote = root.join("remote");
    git(
        &sandbox,
        root,
        &["init", "--quiet", &remote.to_string_lossy()],
    );
    ok(sandbox.commit_file(&remote, "a", "a\n", "a"), "commit");
    let detached = root.join("detached");
    git(
        &sandbox,
        root,
        &[
            "clone",
            "--quiet",
            &remote.to_string_lossy(),
            &detached.to_string_lossy(),
        ],
    );
    git(&sandbox, &detached, &["checkout", "--quiet", "--detach"]);
    git(&sandbox, &detached, &["branch", "--quiet", "-D", "main"]);
    let base = known(&base_of(&detached), "remote-tracking base");
    assert_eq!(
        (base.name.as_str(), base.source),
        ("origin/main", BaseSource::OriginHeadRemote)
    );
    assert_eq!(base.tip.as_str(), rev(&sandbox, &detached, "origin/main"));

    let master = root.join("master");
    git(
        &sandbox,
        root,
        &[
            "init",
            "--quiet",
            "--initial-branch=master",
            &master.to_string_lossy(),
        ],
    );
    ok(sandbox.commit_file(&master, "a", "a\n", "a"), "commit");
    assert_eq!(
        known(&base_of(&master), "master").source,
        BaseSource::Master
    );
    git(&sandbox, &master, &["branch", "main"]);
    assert_eq!(known(&base_of(&master), "main").source, BaseSource::Main);

    let trunk = root.join("trunk");
    git(
        &sandbox,
        root,
        &[
            "init",
            "--quiet",
            "--initial-branch=trunk",
            &trunk.to_string_lossy(),
        ],
    );
    ok(sandbox.commit_file(&trunk, "a", "a\n", "a"), "commit");
    let side = root.join("side");
    git(
        &sandbox,
        &trunk,
        &[
            "worktree",
            "add",
            "--quiet",
            "-b",
            "side",
            &side.to_string_lossy(),
        ],
    );
    let refs = probe.probe_refs(&trunk, AT);
    assert!(unknown_reason(&refs.base, "no base").contains("origin/HEAD"));
    let report = facts_at(&probe, &refs, &side);
    unknown_reason(&report.facts.merge, "merge without a base");
    unknown_reason(&report.facts.lines, "lines without a base");
    assert_eq!(known(&report.facts.untracked, "untracked needs no base"), 0);
}

/// How a controlled runner disturbs one kind of call.
#[derive(Debug, Clone, Copy)]
enum Disturb {
    Fail,
    TimeOut,
}

/// Runs everything for real except calls of one kind.
struct Injecting {
    inner: ProcessGitRunner,
    kind: GitCallKind,
    how: Disturb,
}

impl GitRunner for Injecting {
    fn run(&self, call: &GitCall, timeout: Duration) -> CallOutcome {
        if call.kind() != self.kind {
            return self.inner.run(call, timeout);
        }
        disturbed(self.how)
    }
}

/// What a disturbed call answers: a failure exit, or a timeout.
fn disturbed(how: Disturb) -> CallOutcome {
    match how {
        Disturb::Fail => CallOutcome::Exited {
            code: Some(128),
            stdout: Vec::new(),
            stderr: b"fatal: injected".to_vec(),
        },
        Disturb::TimeOut => CallOutcome::TimedOut,
    }
}

/// Runs everything for real except the `nth` call (0-based) of one kind.
struct InjectingNth {
    inner: ProcessGitRunner,
    kind: GitCallKind,
    nth: usize,
    how: Disturb,
    seen: RefCell<usize>,
}

impl GitRunner for InjectingNth {
    fn run(&self, call: &GitCall, timeout: Duration) -> CallOutcome {
        if call.kind() != self.kind {
            return self.inner.run(call, timeout);
        }
        let index = {
            let mut seen = self.seen.borrow_mut();
            *seen += 1;
            *seen - 1
        };
        if index == self.nth {
            disturbed(self.how)
        } else {
            self.inner.run(call, timeout)
        }
    }
}

#[test]
fn a_failing_own_work_ancestry_proof_leaves_merge_unknown_and_the_rest_known() {
    let dir = temp();
    let estate = built_estate(&dir);
    let refs = real(&estate.sandbox).probe_refs(&estate.repo, AT);
    for how in [Disturb::Fail, Disturb::TimeOut] {
        // The first ancestry call is `in_base`; the second asks whether the newest own work is in
        // the tip.
        let probe = probe_with(
            &estate.sandbox,
            InjectingNth {
                inner: ProcessGitRunner::on_path(),
                kind: GitCallKind::IsAncestor,
                nth: 1,
                how,
                seen: RefCell::new(0),
            },
        );
        let report = facts_at(&probe, &refs, &estate.worktree(estate::MERGED));
        unknown_reason(&report.facts.merge, "merge without the own-work proof");
        assert!(known(&report.in_base, "in_base"), "{how:?}");
        assert_eq!(known(&report.facts.lines, "lines"), (0, 0));
        assert_eq!(known(&report.facts.changed, "changed"), 0);
    }
}

#[test]
fn a_failing_or_timed_out_refs_lane_call_makes_only_its_own_facts_unknown() {
    let dir = temp();
    let estate = built_estate(&dir);
    let baseline_probe = real(&estate.sandbox);
    let baseline = baseline_probe.probe_refs(&estate.repo, AT);

    for how in [Disturb::Fail, Disturb::TimeOut] {
        let probe_for = |kind| {
            probe_with(
                &estate.sandbox,
                Injecting {
                    inner: ProcessGitRunner::on_path(),
                    kind,
                    how,
                },
            )
        };
        let reason_word = match how {
            Disturb::Fail => "injected",
            Disturb::TimeOut => "timed out",
        };
        let wt = |name: &str| estate.worktree(name);

        let probe = probe_for(GitCallKind::WorktreeList);
        let refs = probe.probe_refs(&estate.repo, AT);
        assert!(refs.listing.is_err());
        assert_eq!(
            refs.base, baseline.base,
            "{how:?}: base survives a failed listing"
        );
        assert_eq!(refs.branches, baseline.branches);

        let probe = probe_for(GitCallKind::ForEachRef);
        let refs = probe.probe_refs(&estate.repo, AT);
        assert!(unknown_reason(&refs.base, "base").contains(reason_word));
        unknown_reason(&refs.branches, "branches");
        assert_eq!(refs.listing, baseline.listing);
        let report = facts_at(&probe, &refs, &wt(estate::DIRTY));
        unknown_reason(&report.facts.merge, "merge without refs");
        assert_eq!(known(&report.facts.untracked, "untracked"), 2);

        let probe = probe_for(GitCallKind::IsShallow);
        let refs = probe.probe_refs(&estate.repo, AT);
        unknown_reason(&refs.shallow, "shallow");
        assert_eq!(refs.base, baseline.base);
        let pushed = branch(&refs, estate::PUSHED);
        unknown_reason(
            &pushed
                .pushed
                .first()
                .map_or(GitAnswer::NotAsked, |remote| remote.ahead_behind.clone()),
            "track while the shallow state is unknown",
        );
        let report = facts_at(&probe, &refs, &wt(estate::UNMERGED));
        unknown_reason(&report.facts.merge, "graph fact while shallow is unknown");
        let base_row = facts_at(&probe, &refs, &estate.repo);
        unknown_reason(&base_row.in_base, "the base row while shallow is unknown");
        unknown_reason(&report.facts.lines, "lines while shallow is unknown");
        assert_eq!(known(&report.facts.untracked, "untracked"), 0);
    }
}

#[test]
fn a_failing_or_timed_out_fact_lane_call_makes_only_its_own_facts_unknown() {
    let dir = temp();
    let estate = built_estate(&dir);
    let baseline_probe = real(&estate.sandbox);
    let baseline = baseline_probe.probe_refs(&estate.repo, AT);

    for how in [Disturb::Fail, Disturb::TimeOut] {
        let probe_for = |kind| {
            probe_with(
                &estate.sandbox,
                Injecting {
                    inner: ProcessGitRunner::on_path(),
                    kind,
                    how,
                },
            )
        };
        let reason_word = match how {
            Disturb::Fail => "injected",
            Disturb::TimeOut => "timed out",
        };
        let wt = |name: &str| estate.worktree(name);
        for kind in [GitCallKind::FilterConfig, GitCallKind::Status] {
            let probe = probe_for(kind);
            let report = facts_at(&probe, &baseline, &wt(estate::DIRTY));
            assert!(unknown_reason(&report.facts.changed, "changed").contains(reason_word));
            unknown_reason(&report.facts.untracked, "untracked");
            unknown_reason(&report.facts.conflicted, "conflicted");
            assert_eq!(known(&report.facts.merge, "merge"), MergeState::Empty);
            assert_eq!(known(&report.facts.lines, "lines"), (0, 0));
        }

        // r5 F-7: ordinary refs succeed while the sampled-OID ancestry call fails.
        let probe = probe_for(GitCallKind::IsAncestor);
        let refs = probe.probe_refs(&estate.repo, AT);
        assert_eq!(
            refs.branches, baseline.branches,
            "location, upstream and pushed stay known"
        );
        let report = facts_at(&probe, &refs, &wt(estate::MERGED));
        assert!(unknown_reason(&report.in_base, "in_base").contains(reason_word));
        unknown_reason(&report.facts.merge, "merge depends on in_base");
        assert_eq!(known(&report.facts.lines, "lines"), (0, 0));
        assert_eq!(known(&report.facts.changed, "changed"), 0);

        let probe = probe_for(GitCallKind::Reflog);
        let report = facts_at(&probe, &baseline, &wt(estate::MERGED));
        unknown_reason(&report.facts.merge, "merge without its reflog");
        assert!(known(&report.in_base, "in_base"));

        for kind in [
            GitCallKind::MergeBase,
            GitCallKind::DiffRaw,
            GitCallKind::LogRaw,
        ] {
            let probe = probe_for(kind);
            let report = facts_at(&probe, &baseline, &wt(estate::UNMERGED));
            assert!(unknown_reason(&report.facts.merge, "landed").contains(reason_word));
            assert!(!known(&report.in_base, "in_base"));
            assert_eq!(known(&report.facts.lines, "lines"), (1, 0));
        }

        let probe = probe_for(GitCallKind::Shortstat);
        let report = facts_at(&probe, &baseline, &wt(estate::UNMERGED));
        unknown_reason(&report.facts.lines, "lines");
        assert_eq!(known(&report.facts.merge, "merge"), MergeState::Unmerged);

        let probe = probe_for(GitCallKind::RevListCount);
        let report = facts_at(&probe, &baseline, &wt(estate::PUBLISHED));
        assert_eq!(report.ahead_behind.len(), 1);
        for (_, answer) in &report.ahead_behind {
            unknown_reason(answer, "ahead/behind");
        }
        assert_eq!(known(&report.facts.merge, "merge"), MergeState::Unmerged);

        let probe = probe_for(GitCallKind::Version);
        let report = facts_at(&probe, &baseline, &wt(estate::UNMERGED));
        unknown_reason(&report.facts.lines, "lines without a version");
        unknown_reason(&report.facts.changed, "status without a version");
        unknown_reason(&report.facts.merge, "squash detection without a version");
        assert!(!known(&report.in_base, "in_base reads no blob"));
        let report = facts_at(&probe, &baseline, &wt(estate::MERGED));
        assert_eq!(
            known(&report.facts.merge, "reflog reads no blob"),
            MergeState::Merged
        );
    }
}

/// Answers `git version` with a fixed line and records every call kind it was asked to run.
struct Versioned {
    inner: ProcessGitRunner,
    version: &'static str,
    seen: RefCell<Vec<GitCallKind>>,
}

impl GitRunner for Versioned {
    fn run(&self, call: &GitCall, timeout: Duration) -> CallOutcome {
        self.seen.borrow_mut().push(call.kind());
        if call.kind() == GitCallKind::Version {
            return CallOutcome::Exited {
                code: Some(0),
                stdout: self.version.as_bytes().to_vec(),
                stderr: Vec::new(),
            };
        }
        self.inner.run(call, timeout)
    }
}

#[test]
fn below_git_2_44_no_blob_reading_call_is_launched() {
    let dir = temp();
    let estate = built_estate(&dir);
    for (version, blob_calls_allowed) in [
        ("git version 2.43.7\n", false),
        ("git version 2.44.0\n", true),
    ] {
        let probe = probe_with(
            &estate.sandbox,
            Versioned {
                inner: ProcessGitRunner::on_path(),
                version,
                seen: RefCell::new(Vec::new()),
            },
        );
        let refs = probe.probe_refs(&estate.repo, AT);
        let unmerged = facts_at(&probe, &refs, &estate.worktree(estate::UNMERGED));
        let merged = facts_at(&probe, &refs, &estate.worktree(estate::MERGED));
        let blob_calls: Vec<GitCallKind> = probe
            .runner()
            .seen
            .borrow()
            .iter()
            .copied()
            .filter(|kind| kind.reads_blobs())
            .collect();
        assert_eq!(
            known(&merged.facts.merge, "refs-only merge"),
            MergeState::Merged
        );
        assert!(!known(&unmerged.in_base, "in_base"));
        assert!(refs.branches.value().is_some());
        if blob_calls_allowed {
            for kind in [
                GitCallKind::Status,
                GitCallKind::DiffRaw,
                GitCallKind::LogRaw,
                GitCallKind::Shortstat,
            ] {
                assert!(blob_calls.contains(&kind), "{version}: {kind:?} is asked");
            }
            assert_eq!(known(&unmerged.facts.merge, "merge"), MergeState::Unmerged);
        } else {
            assert_eq!(
                blob_calls,
                Vec::new(),
                "{version}: no blob-reading subprocess"
            );
            for answer in [&unmerged.facts.changed, &unmerged.facts.untracked] {
                assert!(unknown_reason(answer, "status").contains("git < 2.44"));
            }
            assert!(unknown_reason(&unmerged.facts.lines, "lines").contains("git < 2.44"));
            assert!(unknown_reason(&unmerged.facts.merge, "squash").contains("git < 2.44"));
        }
    }
}

/// Records each call's kind and the timeout it was given.
struct Timed {
    inner: ProcessGitRunner,
    seen: RefCell<Vec<(GitCallKind, Duration)>>,
}

impl GitRunner for Timed {
    fn run(&self, call: &GitCall, timeout: Duration) -> CallOutcome {
        self.seen.borrow_mut().push((call.kind(), timeout));
        self.inner.run(call, timeout)
    }
}

#[test]
fn every_fact_lane_call_the_version_read_included_respects_the_lane_budget() {
    let dir = temp();
    let estate = built_estate(&dir);
    let refs = real(&estate.sandbox).probe_refs(&estate.repo, AT);
    let worktree = estate.worktree(estate::UNMERGED);
    let listed = entry(&refs, &worktree);
    let request = ChamberFactRequest {
        path: &worktree,
        head: listed.head.as_ref(),
        branch: listed.branch.as_ref(),
        bare: false,
        refs: &refs,
    };
    let timed = || {
        probe_with(
            &estate.sandbox,
            Timed {
                inner: ProcessGitRunner::on_path(),
                seen: RefCell::new(Vec::new()),
            },
        )
    };

    // Spent before it starts: nothing is launched, not even the version read of a fresh probe.
    let probe = timed();
    let report = probe.probe_chamber(&request, LaneBudget::until(Instant::now()), AT);
    assert_eq!(probe.runner().seen.borrow().as_slice(), &[]);
    for reason in [
        unknown_reason(&report.facts.changed, "changed"),
        unknown_reason(&report.facts.merge, "merge"),
        unknown_reason(&report.facts.lines, "lines"),
    ] {
        assert!(reason.contains("deadline"), "{reason}");
    }

    // A short lane: every call, the first one (the version read) included, gets at most what is
    // left of it.
    let probe = timed();
    let bound = Duration::from_millis(400);
    let _ = probe.probe_chamber(&request, LaneBudget::until(Instant::now() + bound), AT);
    let seen = probe.runner().seen.borrow();
    assert_eq!(
        seen.first().map(|(kind, _)| *kind),
        Some(GitCallKind::Version)
    );
    for (kind, timeout) in seen.iter() {
        assert!(*timeout <= bound, "{kind:?} was given {timeout:?}");
    }
}

type Hook<'a> = Box<dyn FnMut(GitCallKind) + 'a>;

/// Runs every call for real, with a hook before and after each one, so a test can change the
/// repository between two calls of one lane.
struct Hooked<'a> {
    inner: ProcessGitRunner,
    before: RefCell<Hook<'a>>,
    after: RefCell<Hook<'a>>,
}

impl<'a> Hooked<'a> {
    fn new(before: impl FnMut(GitCallKind) + 'a, after: impl FnMut(GitCallKind) + 'a) -> Self {
        Self {
            inner: ProcessGitRunner::on_path(),
            before: RefCell::new(Box::new(before)),
            after: RefCell::new(Box::new(after)),
        }
    }
}

impl GitRunner for Hooked<'_> {
    fn run(&self, call: &GitCall, timeout: Duration) -> CallOutcome {
        (self.before.borrow_mut())(call.kind());
        let outcome = self.inner.run(call, timeout);
        (self.after.borrow_mut())(call.kind());
        outcome
    }
}

#[test]
fn line_counts_stay_bound_to_the_sampled_base_when_a_merge_moves_it() {
    let dir = temp();
    let estate = built_estate(&dir);
    let sandbox = &estate.sandbox;
    let probe = real(sandbox);
    let worktree = estate.worktree(estate::UNMERGED);
    let refs = probe.probe_refs(&estate.repo, AT);
    let main_before = rev(sandbox, &estate.repo, "main");

    // A true merge moves main and the merge base between the sample and the fact lane.
    git(
        sandbox,
        &estate.repo,
        &[
            "merge",
            "--quiet",
            "--no-ff",
            "-m",
            "late merge",
            estate::UNMERGED,
        ],
    );
    let fresh = probe.probe_refs(&estate.repo, AT);
    assert_eq!(
        known(&facts_at(&probe, &fresh, &worktree).facts.lines, "fresh"),
        (0, 0),
        "control: against the moved base nothing is left to count"
    );
    assert_eq!(
        known(&facts_at(&probe, &refs, &worktree).facts.lines, "sampled"),
        (1, 0),
        "the count is true of the base the refs lane sampled"
    );
    git(
        sandbox,
        &estate.repo,
        &["reset", "--quiet", "--hard", &main_before],
    );
}

#[test]
fn a_base_moved_and_restored_between_the_lanes_does_not_rebind_any_answer() {
    let dir = temp();
    let estate = built_estate(&dir);
    let sandbox = &estate.sandbox;
    let probe = real(sandbox);
    let refs = probe.probe_refs(&estate.repo, AT);
    let main_before = rev(sandbox, &estate.repo, "main");

    // A squash of `unmerged` lands on main after the refs lane sampled it.
    git(
        sandbox,
        &estate.repo,
        &["merge", "--quiet", "--squash", estate::UNMERGED],
    );
    git(
        sandbox,
        &estate.repo,
        &["commit", "--quiet", "-m", "late squash"],
    );
    let fresh = probe.probe_refs(&estate.repo, AT);
    assert_eq!(
        known(
            &facts_at(&probe, &fresh, &estate.worktree(estate::UNMERGED))
                .facts
                .merge,
            "fresh"
        ),
        MergeState::Landed { files: 1 },
        "control: against the moved base the squash is visible"
    );
    let stale = facts_at(&probe, &refs, &estate.worktree(estate::UNMERGED));
    assert_eq!(
        known(&stale.facts.merge, "bound to the sampled base"),
        MergeState::Unmerged,
        "the answer is true of the commits the refs lane sampled"
    );
    git(
        sandbox,
        &estate.repo,
        &["reset", "--quiet", "--hard", &main_before],
    );
    let restored = facts_at(&probe, &refs, &estate.worktree(estate::UNMERGED));
    assert_eq!(
        known(&restored.facts.merge, "restored"),
        MergeState::Unmerged
    );
}

#[test]
fn a_branch_moved_away_and_back_during_the_fact_lane_keeps_its_sampled_ancestry() {
    let dir = temp();
    let estate = built_estate(&dir);
    let sandbox = &estate.sandbox;
    let worktree = estate.worktree(estate::MERGED);
    let refs = real(sandbox).probe_refs(&estate.repo, AT);
    let tip = rev(sandbox, &worktree, "HEAD");

    // Moved away (a new commit outside the base) just before the ancestry call, back after it.
    let probe = probe_with(
        sandbox,
        Hooked::new(
            |kind| {
                if kind == GitCallKind::IsAncestor {
                    git(
                        sandbox,
                        &worktree,
                        &["commit", "--quiet", "--allow-empty", "-m", "away"],
                    );
                }
            },
            |kind| {
                if kind == GitCallKind::IsAncestor {
                    git(sandbox, &worktree, &["reset", "--quiet", "--hard", &tip]);
                }
            },
        ),
    );
    let report = facts_at(&probe, &refs, &worktree);
    assert!(known(&report.in_base, "in_base from the sampled tip"));
    assert!(
        !matches!(
            report.facts.merge,
            GitAnswer::Known {
                value: MergeState::Unmerged,
                ..
            }
        ),
        "never unmerged from a moved ref: {:?}",
        report.facts.merge
    );

    // Deleted and restored around the ancestry call.
    let refname = format!("refs/heads/{}", estate::MERGED);
    let probe = probe_with(
        sandbox,
        Hooked::new(
            |kind| {
                if kind == GitCallKind::IsAncestor {
                    git(sandbox, &estate.repo, &["update-ref", "-d", &refname]);
                }
            },
            |kind| {
                if kind == GitCallKind::IsAncestor {
                    git(sandbox, &estate.repo, &["update-ref", &refname, &tip]);
                }
            },
        ),
    );
    let report = facts_at(&probe, &refs, &worktree);
    assert!(known(
        &report.in_base,
        "in_base of a deleted-and-restored branch"
    ));

    // Moved just before the reflog read: the reflog no longer ends at the sampled tip.
    let probe = probe_with(
        sandbox,
        Hooked::new(
            |kind| {
                if kind == GitCallKind::Reflog {
                    git(
                        sandbox,
                        &worktree,
                        &["commit", "--quiet", "--allow-empty", "-m", "moved"],
                    );
                }
            },
            |_| {},
        ),
    );
    let report = facts_at(&probe, &refs, &worktree);
    assert!(
        unknown_reason(&report.facts.merge, "reflog of a moved ref")
            .contains("moved while agentlemancer looked")
    );
}

#[test]
fn a_branch_recreated_at_the_same_tip_with_its_own_commit_turns_from_empty_to_merged() {
    let dir = temp();
    let sandbox = ok(GitSandbox::new(dir.path()), "sandbox");
    let root = sandbox.root();
    let repo = root.join("repo");
    git(
        &sandbox,
        root,
        &["init", "--quiet", &repo.to_string_lossy()],
    );
    let before = ok(sandbox.commit_file(&repo, "x.txt", "x\n", "x"), "x");
    let tip = ok(sandbox.commit_file(&repo, "w.txt", "w\n", "w"), "w");
    let worktree = root.join("recreated");
    git(
        &sandbox,
        &repo,
        &[
            "worktree",
            "add",
            "--quiet",
            "-b",
            "recreated",
            &worktree.to_string_lossy(),
            "main",
        ],
    );
    let probe = real(&sandbox);
    let refs = probe.probe_refs(&repo, AT);
    assert_eq!(
        known(&facts_at(&probe, &refs, &worktree).facts.merge, "first"),
        MergeState::Empty
    );

    git(&sandbox, &worktree, &["checkout", "--quiet", "--detach"]);
    git(&sandbox, &repo, &["branch", "--quiet", "-D", "recreated"]);
    git(&sandbox, &repo, &["branch", "recreated", &before]);
    git(&sandbox, &worktree, &["checkout", "--quiet", "recreated"]);
    let again = ok(
        sandbox.commit_file(&worktree, "w.txt", "w\n", "w"),
        "same commit again",
    );
    assert_eq!(again, tip, "same tip, same ids");

    let refs = probe.probe_refs(&repo, AT);
    assert_eq!(
        known(&facts_at(&probe, &refs, &worktree).facts.merge, "recreated"),
        MergeState::Merged,
        "the reflog's own history decides, not the tips"
    );
}

// ---------------------------------------------------------------------------------------------
// Arc 17 slice 2 (Q8 (a)): the last commit, read for the sampled HEAD through the
// fact lane's guarded builder, from the real listing parser and producer.

/// The sandbox's fixed commit date, `2026-01-01T00:00:00Z`, in UTC milliseconds.
const SANDBOX_COMMITTED: i64 = 1_767_225_600_000;

/// A repository with one commit on `main`, in its own sandbox.
fn one_commit_repo(dir: &tempfile::TempDir, subject: &str) -> (GitSandbox, PathBuf) {
    let sandbox = ok(GitSandbox::new(dir.path()), "sandbox");
    let repo = sandbox.root().join("repo");
    git(
        &sandbox,
        sandbox.root(),
        &["init", "--quiet", &repo.to_string_lossy()],
    );
    ok(
        sandbox.commit_file(&repo, "a.txt", "a\n", subject),
        "commit",
    );
    (sandbox, repo)
}

/// The last commit's oid and subject, when Known.
fn last_commit(report: &ChamberFactReport) -> (String, String, i64) {
    let summary = known(&report.facts.last_commit, "last commit");
    (
        summary.oid.as_str().to_owned(),
        summary.subject,
        summary.at.as_millis(),
    )
}

/// How many calls of `kind` a recording probe made.
fn calls_of(probe: &WorktreeProbe<Recording>, kind: GitCallKind) -> usize {
    probe
        .runner()
        .calls
        .borrow()
        .iter()
        .filter(|call| call.kind() == kind)
        .count()
}

#[test]
fn the_last_commit_is_the_sampled_heads_subject_and_committer_date() {
    let dir = temp();
    let (sandbox, repo) = one_commit_repo(&dir, "first subject");
    let probe = recording(&sandbox);
    let refs = probe.probe_refs(&repo, AT);
    let head = rev(&sandbox, &repo, "HEAD");
    assert_eq!(
        last_commit(&facts_at(&probe, &refs, &repo)),
        (head.clone(), "first subject".to_owned(), SANDBOX_COMMITTED)
    );
    let call = recorded(&probe, GitCallKind::LastCommit);
    let argv: Vec<&OsStr> = call.argv().iter().map(OsString::as_os_str).collect();
    assert!(
        argv.ends_with(&[
            OsStr::new("log"),
            OsStr::new("-1"),
            OsStr::new("--no-show-signature"),
            OsStr::new("--format=%s%x00%cI"),
            OsStr::new(&head),
            OsStr::new("--"),
        ]),
        "the sampled oid, never the name HEAD: {argv:?}"
    );

    // A subject with control characters and a byte that is not UTF-8: kept, decoded lossily.
    // `git commit` rewrites invalid UTF-8 as Latin-1, so the raw object is written directly, as a
    // foreign tool could.
    let tree = rev(&sandbox, &repo, "HEAD^{tree}");
    let object = dir.path().join("commit-object");
    let mut bytes = format!(
        "tree {tree}\nparent {head}\n\
         author agentlemancer tests <tests@agentlemancer.invalid> 1767225600 +0000\n\
         committer agentlemancer tests <tests@agentlemancer.invalid> 1767225600 +0000\n\n"
    )
    .into_bytes();
    bytes.extend_from_slice(b"bell\x07 esc\x1b[2J \xff end\n");
    ok(std::fs::write(&object, bytes), "the commit object");
    let raw = git(
        &sandbox,
        &repo,
        &[
            "hash-object",
            "-t",
            "commit",
            "-w",
            &object.to_string_lossy(),
        ],
    );
    git(&sandbox, &repo, &["update-ref", "refs/heads/main", &raw]);
    let refs = probe.probe_refs(&repo, AT);
    assert_eq!(
        last_commit(&facts_at(&probe, &refs, &repo)),
        (
            raw,
            "bell\u{7} esc\u{1b}[2J \u{fffd} end".to_owned(),
            SANDBOX_COMMITTED
        )
    );
}

#[test]
fn an_unborn_branch_has_no_last_commit_and_git_log_is_not_run() {
    let dir = temp();
    let sandbox = ok(GitSandbox::new(dir.path()), "sandbox");
    let repo = sandbox.root().join("unborn");
    git(
        &sandbox,
        sandbox.root(),
        &["init", "--quiet", &repo.to_string_lossy()],
    );
    let probe = recording(&sandbox);
    let refs = probe.probe_refs(&repo, AT);
    assert!(
        entry(&refs, &repo).head.as_ref().is_some_and(Oid::is_null),
        "git lists an unborn HEAD as the null id"
    );
    assert_eq!(
        facts_at(&probe, &refs, &repo).facts.last_commit,
        GitAnswer::NotApplicable(Inapplicable::Unborn)
    );
    assert_eq!(calls_of(&probe, GitCallKind::LastCommit), 0);
}

#[test]
fn without_a_head_sample_the_last_commit_is_not_asked() {
    let dir = temp();
    let (sandbox, repo) = one_commit_repo(&dir, "subject");
    let probe = recording(&sandbox);
    let refs = probe.probe_refs(&repo, AT);
    let branch = BranchName::new("main".to_owned());
    let report = probe.probe_chamber(
        &ChamberFactRequest {
            path: &repo,
            head: None,
            branch: Some(&branch),
            bare: false,
            refs: &refs,
        },
        LaneBudget::unbounded(),
        AT,
    );
    assert_eq!(report.facts.last_commit, GitAnswer::NotAsked);
    assert_eq!(calls_of(&probe, GitCallKind::LastCommit), 0);
}

#[test]
fn a_failing_or_timed_out_last_commit_call_is_unknown_and_nothing_else_is() {
    let dir = temp();
    let (sandbox, repo) = one_commit_repo(&dir, "subject");
    let refs = real(&sandbox).probe_refs(&repo, AT);
    for (how, word) in [(Disturb::Fail, "injected"), (Disturb::TimeOut, "timed out")] {
        let probe = probe_with(
            &sandbox,
            Injecting {
                inner: ProcessGitRunner::on_path(),
                kind: GitCallKind::LastCommit,
                how,
            },
        );
        let report = facts_at(&probe, &refs, &repo);
        assert!(
            unknown_reason(&report.facts.last_commit, "last commit").contains(word),
            "{how:?}"
        );
        assert_eq!(known(&report.facts.untracked, "untracked"), 0);
        assert_eq!(
            report.facts.merge,
            GitAnswer::NotApplicable(Inapplicable::IsTheBase)
        );
    }
}

#[test]
fn a_head_moved_away_and_back_during_the_fact_lane_keeps_the_sampled_commits_summary() {
    let dir = temp();
    let (sandbox, repo) = one_commit_repo(&dir, "sampled");
    let refs = real(&sandbox).probe_refs(&repo, AT);
    let sampled = rev(&sandbox, &repo, "HEAD");
    let (sandbox, repo, sampled) = (&sandbox, repo.as_path(), sampled.as_str());
    let away = |restore: bool| {
        probe_with(
            sandbox,
            Hooked::new(
                move |kind| {
                    if kind == GitCallKind::LastCommit {
                        git(
                            sandbox,
                            repo,
                            &["commit", "--quiet", "--allow-empty", "-m", "moved away"],
                        );
                    }
                },
                move |kind| {
                    if restore && kind == GitCallKind::LastCommit {
                        git(sandbox, repo, &["reset", "--quiet", "--hard", sampled]);
                    }
                },
            ),
        )
    };
    for restore in [true, false] {
        let report = facts_at(&away(restore), &refs, repo);
        assert_eq!(
            last_commit(&report),
            (sampled.to_owned(), "sampled".to_owned(), SANDBOX_COMMITTED),
            "restored: {restore}"
        );
    }
    assert_ne!(
        rev(sandbox, repo, "HEAD"),
        sampled,
        "control: HEAD did move"
    );
}

// ---------------------------------------------------------------------------------------------
// Arc 17 slice 2 (`[gone]`): a configured upstream git reports gone, from the refs
// lane's existing `%(upstream:track)`. Remotes are configured and never contacted; a prune is
// the deletion of the remote-tracking ref (`update-ref -d`), which is all `fetch --prune` does
// locally.

/// A repository with remotes `origin` and `backup` (never contacted) and three branches, each a
/// linked worktree beside it: `pruned` (its only remote-tracking ref, its upstream, deleted),
/// `moved` (upstream `origin/moved` deleted while `backup/moved` exists) and `kept` (upstream
/// `origin/kept` present).
fn upstreamed_repo(sandbox: &GitSandbox) -> PathBuf {
    let root = sandbox.root();
    let repo = root.join("repo");
    git(sandbox, root, &["init", "--quiet", &repo.to_string_lossy()]);
    let tip = ok(sandbox.commit_file(&repo, "a.txt", "a\n", "a"), "commit");
    for remote in ["origin", "backup"] {
        let url = root.join(format!("{remote}.git"));
        git(
            sandbox,
            &repo,
            &["remote", "add", remote, &url.to_string_lossy()],
        );
    }
    for (name, remote_refs, upstream) in [
        ("pruned", &["origin"][..], "origin"),
        ("moved", &["origin", "backup"][..], "origin"),
        ("kept", &["origin"][..], "origin"),
    ] {
        git(
            sandbox,
            &repo,
            &[
                "worktree",
                "add",
                "--quiet",
                "-b",
                name,
                &root.join(name).to_string_lossy(),
                "main",
            ],
        );
        for remote in remote_refs {
            git(
                sandbox,
                &repo,
                &["update-ref", &format!("refs/remotes/{remote}/{name}"), &tip],
            );
        }
        git(
            sandbox,
            &repo,
            &[
                "branch",
                "--quiet",
                &format!("--set-upstream-to={upstream}/{name}"),
                name,
            ],
        );
    }
    for pruned in ["refs/remotes/origin/pruned", "refs/remotes/origin/moved"] {
        git(sandbox, &repo, &["update-ref", "-d", pruned]);
    }
    repo
}

#[test]
fn a_pruned_upstream_reads_gone_beside_its_pushed_remotes_and_an_unpruned_one_does_not() {
    let dir = temp();
    let sandbox = ok(GitSandbox::new(dir.path()), "sandbox");
    let repo = upstreamed_repo(&sandbox);
    let refs = real(&sandbox).probe_refs(&repo, AT);
    let read = |name: &str| {
        let facts = branch(&refs, name);
        (
            facts.upstream.as_ref().map(|name| name.as_str().to_owned()),
            facts.upstream_gone,
            facts
                .pushed
                .iter()
                .map(|pushed| pushed.remote.as_str().to_owned())
                .collect::<Vec<_>>(),
        )
    };
    assert_eq!(
        read("pruned"),
        (Some("refs/remotes/origin/pruned".to_owned()), true, vec![]),
        "the single-remote prune: configured, gone, pushed nowhere"
    );
    assert_eq!(
        read("moved"),
        (
            Some("refs/remotes/origin/moved".to_owned()),
            true,
            vec!["backup".to_owned()]
        ),
        "origin gone while backup holds the branch"
    );
    assert_eq!(
        read("kept"),
        (
            Some("refs/remotes/origin/kept".to_owned()),
            false,
            vec!["origin".to_owned()]
        ),
        "no prune: nothing says gone"
    );
    assert_eq!(read("main"), (None, false, vec![]), "no upstream");
}

#[test]
fn folder_presence_follows_symlinks_and_never_calls_a_non_directory_present() {
    let dir = temp();
    let root = dir.path();
    let real_dir = root.join("real");
    ok(std::fs::create_dir(&real_dir), "dir");
    let to_dir = root.join("to-dir");
    ok(std::os::unix::fs::symlink(&real_dir, &to_dir), "symlink");
    let dangling = root.join("dangling");
    ok(
        std::os::unix::fs::symlink(root.join("nowhere"), &dangling),
        "dangling symlink",
    );
    let file = root.join("file");
    ok(std::fs::write(&file, "x"), "file");

    assert_eq!(
        folder_presence(&to_dir, AT),
        GitAnswer::known(FolderPresence::Present, AT)
    );
    assert_eq!(
        folder_presence(&dangling, AT),
        GitAnswer::known(FolderPresence::Gone, AT)
    );
    assert_eq!(
        folder_presence(&root.join("absent"), AT),
        GitAnswer::known(FolderPresence::Gone, AT)
    );
    assert!(
        unknown_reason(&folder_presence(&file, AT), "a regular file").contains("not a directory")
    );
}

#[test]
fn a_bare_hub_is_recognised_from_its_own_path_and_its_entry_has_no_working_tree_facts() {
    let dir = temp();
    let sandbox = ok(GitSandbox::new(dir.path()), "sandbox");
    let root = sandbox.root();
    let seed = root.join("seed");
    git(
        &sandbox,
        root,
        &["init", "--quiet", &seed.to_string_lossy()],
    );
    ok(sandbox.commit_file(&seed, "a", "a\n", "a"), "commit");
    let hub = root.join("hub.git");
    git(
        &sandbox,
        root,
        &[
            "clone",
            "--quiet",
            "--bare",
            &seed.to_string_lossy(),
            &hub.to_string_lossy(),
        ],
    );
    let linked = root.join("linked");
    git(
        &sandbox,
        &hub,
        &[
            "worktree",
            "add",
            "--quiet",
            "-b",
            "work",
            &linked.to_string_lossy(),
            "main",
        ],
    );
    let plain = root.join("plain");
    ok(std::fs::create_dir(&plain), "plain");

    let probe = real(&sandbox);
    assert_eq!(probe.is_bare_hub(&hub, AT), Ok(true));
    assert_eq!(probe.is_bare_hub(&seed, AT), Ok(false));
    assert_eq!(probe.is_bare_hub(&linked, AT), Ok(false));
    assert_eq!(probe.is_bare_hub(&plain, AT), Ok(false));
    assert_eq!(probe.is_bare_hub(&root.join("absent"), AT), Ok(false));

    // Odd but valid repository paths: a newline and a non-UTF-8 byte.
    for name in [
        OsString::from("odd\nname.git"),
        std::os::unix::ffi::OsStringExt::from_vec(b"odd\xff.git".to_vec()),
    ] {
        let odd = root.join(&name);
        ok(std::fs::create_dir(&odd), "odd dir");
        git(&sandbox, &odd, &["init", "--quiet", "--bare", "."]);
        assert_eq!(probe.is_bare_hub(&odd, AT), Ok(true), "{name:?}");
    }

    // A git directory git cannot read is a failure, never "not a repository".
    let broken = root.join("broken.git");
    git(
        &sandbox,
        root,
        &["init", "--quiet", "--bare", &broken.to_string_lossy()],
    );
    ok(
        std::fs::write(broken.join("config"), "[broken\n"),
        "broken config",
    );
    let failure = probe.is_bare_hub(&broken, AT);
    assert!(
        matches!(&failure, Err(failure) if failure.found.contains("bad config")),
        "{failure:?}"
    );
    for how in [Disturb::Fail, Disturb::TimeOut] {
        let probe = probe_with(
            &sandbox,
            Injecting {
                inner: ProcessGitRunner::on_path(),
                kind: GitCallKind::IsBareHub,
                how,
            },
        );
        assert!(probe.is_bare_hub(&hub, AT).is_err(), "{how:?} is an error");
    }

    let refs = probe.probe_refs(&hub, AT);
    let hub_entry = entry(&refs, &hub);
    assert!(hub_entry.bare && hub_entry.head.is_none());
    let report = facts_at(&probe, &refs, &hub);
    assert_eq!(
        report.facts.changed,
        GitAnswer::NotApplicable(Inapplicable::BareRepository)
    );
    assert_eq!(
        report.facts.lines,
        GitAnswer::NotApplicable(Inapplicable::BareRepository)
    );
    assert_eq!(
        report.facts.last_commit,
        GitAnswer::NotApplicable(Inapplicable::BareRepository),
        "a bare hub's own row has no HEAD sample to read a commit for"
    );
    // A bare repository does not log ref updates by default (`core.logAllRefUpdates`), so a
    // linked worktree's empty branch cannot be proven empty: Unknown, never a guess.
    let linked_facts = facts_at(&probe, &refs, &linked);
    assert!(unknown_reason(&linked_facts.facts.merge, "linked").contains("no reflog"));
    assert!(known(&linked_facts.in_base, "in_base"));
    assert_eq!(known(&linked_facts.facts.untracked, "untracked"), 0);
}

/// Records every call a real runner makes.
struct Recording {
    inner: ProcessGitRunner,
    calls: RefCell<Vec<GitCall>>,
}

impl GitRunner for Recording {
    fn run(&self, call: &GitCall, timeout: Duration) -> CallOutcome {
        self.calls.borrow_mut().push(call.clone());
        self.inner.run(call, timeout)
    }
}

fn recording(sandbox: &GitSandbox) -> WorktreeProbe<Recording> {
    probe_with(
        sandbox,
        Recording {
            inner: ProcessGitRunner::on_path(),
            calls: RefCell::new(Vec::new()),
        },
    )
}

/// Every fact of every estate repository, `rounds` times, through `probe`.
fn observe_everything<R: GitRunner>(
    estate: &WorktreeEstate,
    probe: &WorktreeProbe<R>,
    rounds: usize,
) {
    for _ in 0..rounds {
        let refs = probe.probe_refs(&estate.repo, AT);
        for listed in entries(&refs) {
            let _ = facts_at(probe, &refs, &listed.path);
            let _ = folder_presence(&listed.path, AT);
            let _ = created(&listed.path, listed.path == estate.repo, AT);
            // R44's two push-destination calls, asked in each branch's own worktree.
            if let Some(branch) = &listed.branch {
                let _ = probe.resolve_push(&listed.path, branch, &GithubHosts::default());
            }
        }
        let _ = probe.is_bare_hub(&estate.remote, AT);
        let filtered = probe.probe_refs(&estate.filtered, AT);
        let _ = facts_at(probe, &filtered, &estate.filtered);
        let _ = partial_published(estate, probe);
    }
}

/// The fact lane for the partial clone's local `published` branch, whose blobs were never
/// fetched, asked in the clone's own folder.
fn partial_published<R: GitRunner>(
    estate: &WorktreeEstate,
    probe: &WorktreeProbe<R>,
) -> ChamberFactReport {
    let refs = probe.probe_refs(&estate.partial, AT);
    let published = branch(&refs, estate::PUBLISHED);
    let name = BranchName::new(estate::PUBLISHED.to_owned());
    probe.probe_chamber(
        &ChamberFactRequest {
            path: &estate.partial,
            head: Some(&published.tip),
            branch: Some(&name),
            bare: false,
            refs: &refs,
        },
        LaneBudget::unbounded(),
        AT,
    )
}

/// Every file under `root`: bytes, mode and mtime (directories by mode and mtime).
fn snapshot(root: &Path) -> BTreeMap<PathBuf, (u32, i128, Vec<u8>)> {
    use std::os::unix::fs::MetadataExt as _;
    let mut found = BTreeMap::new();
    let mut pending = vec![root.to_path_buf()];
    while let Some(path) = pending.pop() {
        let metadata = ok(std::fs::symlink_metadata(&path), "metadata");
        let mtime =
            i128::from(metadata.mtime()) * 1_000_000_000 + i128::from(metadata.mtime_nsec());
        let bytes = if metadata.is_file() {
            ok(std::fs::read(&path), "read")
        } else {
            Vec::new()
        };
        if metadata.is_dir() {
            for child in ok(std::fs::read_dir(&path), "read_dir") {
                pending.push(ok(child, "dir entry").path());
            }
        }
        found.insert(path, (metadata.mode(), mtime, bytes));
    }
    found
}

fn packs(repo: &Path) -> usize {
    std::fs::read_dir(repo.join(".git/objects/pack"))
        .map(|dir| dir.filter_map(Result::ok).count())
        .unwrap_or_default()
}

#[test]
fn observing_the_estate_changes_no_byte_and_runs_no_program() {
    let dir = temp();
    let estate = built_estate(&dir);
    let probe = real(&estate.sandbox);
    let before = snapshot(dir.path());

    observe_everything(&estate, &probe, 3);

    let after = snapshot(dir.path());
    let changed: Vec<&PathBuf> = after
        .iter()
        .filter(|(path, value)| before.get(*path) != Some(*value))
        .map(|(path, _)| path)
        .chain(before.keys().filter(|path| !after.contains_key(*path)))
        .collect();
    assert_eq!(
        changed,
        Vec::<&PathBuf>::new(),
        "nothing under the estate changed"
    );
    assert!(!estate.filter_marker.exists(), "the clean filter never ran");
    assert!(
        !estate.process_filter_marker.exists(),
        "the process filter never started"
    );

    let filtered = probe.probe_refs(&estate.filtered, AT);
    let report = facts_at(&probe, &filtered, &estate.filtered);
    assert!(
        unknown_reason(&report.facts.changed, "changed under a filter")
            .contains("clean filter is configured")
    );
    assert_eq!(known(&report.facts.untracked, "untracked"), 0);
    assert_eq!(
        known(
            &report.facts.conflicted,
            "conflicted under suppressed filters"
        ),
        0
    );

    let partial = partial_published(&estate, &probe);
    unknown_reason(&partial.facts.lines, "lines that would need a lazy fetch");
}

/// Runs a recorded call again, after `edit` changed its argv and environment, in a throwaway
/// copy of the estate (the paths in the argv are rewritten to the copy).
fn rerun_in_copy(
    call: &GitCall,
    from: &Path,
    to: &Path,
    edit: impl FnOnce(&mut Vec<OsString>, &mut Vec<(OsString, OsString)>),
) -> std::process::Output {
    let from = from.to_string_lossy().into_owned();
    let to = to.to_string_lossy().into_owned();
    let mut argv: Vec<OsString> = call
        .argv()
        .iter()
        .map(|arg| OsString::from(arg.to_string_lossy().replace(&from, &to)))
        .collect();
    let mut env: Vec<(OsString, OsString)> = call.env().vars().to_vec();
    edit(&mut argv, &mut env);
    ok(
        Command::new("git")
            .env_clear()
            .envs(env)
            .args(argv)
            .output(),
        "rerunning a recorded call",
    )
}

/// Copies `from` to `to` in-process (no child, so no inherited environment), keeping symlinks,
/// file modes and file mtimes, which the stale-stat control depends on.
/// Drops the `-c filter.<name>.…` overrides from a recorded argv, re-enabling that one driver.
fn enable_filter(argv: &mut Vec<OsString>, name: &str) {
    let prefix = format!("filter.{name}.");
    let mut kept = Vec::new();
    let mut words = std::mem::take(argv).into_iter().peekable();
    while let Some(word) = words.next() {
        if word == "-c"
            && words
                .peek()
                .is_some_and(|next| next.to_string_lossy().starts_with(&prefix))
        {
            words.next();
            continue;
        }
        kept.push(word);
    }
    *argv = kept;
}

fn copy_tree(from: &Path, to: &Path) {
    let metadata = ok(std::fs::symlink_metadata(from), "metadata");
    if metadata.file_type().is_symlink() {
        let target = ok(std::fs::read_link(from), "read_link");
        ok(std::os::unix::fs::symlink(target, to), "symlink");
    } else if metadata.is_dir() {
        ok(std::fs::create_dir(to), "create_dir");
        for child in ok(std::fs::read_dir(from), "read_dir") {
            let child = ok(child, "dir entry");
            copy_tree(&child.path(), &to.join(child.file_name()));
        }
    } else {
        ok(std::fs::copy(from, to), "copy");
        let file = ok(std::fs::File::open(to), "open copy");
        ok(
            file.set_modified(ok(metadata.modified(), "mtime")),
            "set mtime",
        );
    }
}

fn recorded(probe: &WorktreeProbe<Recording>, kind: GitCallKind) -> GitCall {
    match probe
        .runner()
        .calls
        .borrow()
        .iter()
        .find(|call| call.kind() == kind)
    {
        Some(call) => call.clone(),
        None => panic!("a {kind:?} call must have been made"),
    }
}

#[test]
fn each_guard_is_load_bearing_in_a_throwaway_copy() {
    let dir = temp();
    let estate = built_estate(&dir);
    let original = estate.sandbox.root().to_path_buf();
    let copies = temp();
    let copy = copies.path().join("estate");
    copy_tree(&original, &copy);

    // The status the probe runs, without `--no-optional-locks`, rewrites the stale-stat index.
    let probe = recording(&estate.sandbox);
    let refs = probe.probe_refs(&estate.repo, AT);
    let _ = facts_at(&probe, &refs, &estate.repo);
    let status = recorded(&probe, GitCallKind::Status);
    let index = copy.join("repo/.git/index");
    let index_before = ok(std::fs::read(&index), "index");
    let output = rerun_in_copy(&status, &original, &copy, |argv, _| {
        argv.retain(|arg| arg != "--no-optional-locks");
    });
    assert!(output.status.success());
    assert_ne!(
        ok(std::fs::read(&index), "index"),
        index_before,
        "control: the index was written"
    );

    // The diff the probe runs, without `GIT_NO_LAZY_FETCH`, fetches into the partial clone.
    let probe = recording(&estate.sandbox);
    let _ = partial_published(&estate, &probe);
    let shortstat = recorded(&probe, GitCallKind::Shortstat);
    let packs_before = packs(&copy.join("partial"));
    let output = rerun_in_copy(&shortstat, &original, &copy, |_, env| {
        env.retain(|(name, _)| name != "GIT_NO_LAZY_FETCH");
    });
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(
        packs(&copy.join("partial")) > packs_before,
        "control: a pack was fetched"
    );

    // The status the probe runs, without the discovered filters disabled, runs the filter.
    let probe = recording(&estate.sandbox);
    let refs = probe.probe_refs(&estate.filtered, AT);
    let _ = facts_at(&probe, &refs, &estate.filtered);
    let status = recorded(&probe, GitCallKind::Status);
    assert!(
        status
            .argv()
            .iter()
            .any(|arg| arg == "filter.marker.clean="),
        "the filter was disabled from the discovery query's own output: {:?}",
        status.argv()
    );
    // Two controls, one filter each, so neither depends on how git handles the other: the
    // process-only filter's script fails its protocol on purpose (starting it is the harm), so
    // only its marker is asserted; the clean filter's status must also succeed.
    let process_only = rerun_in_copy(&status, &original, &copy, |argv, _| {
        enable_filter(argv, "procmarker");
    });
    assert!(
        copy.join("markers/process-filter-ran").exists(),
        "control: the process-only filter started without the guard ({:?})",
        process_only.status
    );
    assert!(
        !copy.join("markers/filter-ran").exists(),
        "the clean filter stayed disabled"
    );
    let clean = rerun_in_copy(&status, &original, &copy, |argv, _| {
        enable_filter(argv, "marker");
    });
    assert!(
        clean.status.success(),
        "{}",
        String::from_utf8_lossy(&clean.stderr)
    );
    assert!(
        copy.join("markers/filter-ran").exists(),
        "control: the clean filter ran without the guard"
    );
    assert!(!estate.filter_marker.exists());
    assert!(!estate.process_filter_marker.exists());
}

/// A history read's argv: `--no-show-signature`, the sampled oid (never the name `HEAD`) just
/// before the closing `--`.
fn reads_a_sampled_oid(argv: &[&OsStr]) -> bool {
    argv.contains(&OsStr::new("--no-show-signature"))
        && !argv.contains(&OsStr::new("HEAD"))
        && argv.last() == Some(&OsStr::new("--"))
        && argv
            .iter()
            .rev()
            .nth(1)
            .is_some_and(|oid| Oid::parse(&oid.to_string_lossy()).is_some())
}

#[test]
fn every_call_carries_its_guards_and_no_call_writes_or_fetches() {
    let dir = temp();
    let estate = built_estate(&dir);
    let probe = recording(&estate.sandbox);
    observe_everything(&estate, &probe, 1);
    let calls = probe.runner().calls.borrow();

    let kinds: BTreeSet<GitCallKind> = calls.iter().map(GitCall::kind).collect();
    assert_eq!(
        kinds,
        GitCallKind::ALL.into_iter().collect(),
        "every kind was exercised"
    );

    let forbidden = [
        "fetch",
        "ls-remote",
        "merge-tree",
        "commit-tree",
        "gc",
        "maintenance",
        "update-ref",
        "push",
        "pull",
        "checkout",
        "switch",
        "reset",
        "add",
        "remove",
        "prune",
        "move",
        "lock",
        "repair",
    ];
    for call in calls.iter() {
        let argv: Vec<&OsStr> = call.argv().iter().map(OsString::as_os_str).collect();
        assert_eq!(argv.first().copied(), Some(OsStr::new("-C")), "{argv:?}");
        let leading: Vec<&OsStr> = argv
            .iter()
            .skip(2)
            .take(EXPECTED_LEADING.len())
            .copied()
            .collect();
        assert_eq!(leading, EXPECTED_LEADING.map(OsStr::new), "{argv:?}");
        for word in &argv {
            assert!(
                !forbidden.iter().any(|bad| *word == OsStr::new(bad)),
                "{argv:?}"
            );
        }
        let has = |flag: &str| argv.contains(&OsStr::new(flag));
        match call.kind() {
            GitCallKind::DiffRaw | GitCallKind::Shortstat => {
                assert!(
                    has("--no-ext-diff") && has("--no-textconv") && has("--no-renames"),
                    "{argv:?}"
                );
            }
            GitCallKind::Status => assert!(
                has("--ignore-submodules=all") && has("--no-renames"),
                "{argv:?}"
            ),
            GitCallKind::LogRaw | GitCallKind::Reflog => {
                assert!(has("--no-show-signature"), "{argv:?}");
            }
            GitCallKind::LastCommit => assert!(reads_a_sampled_oid(&argv), "{argv:?}"),
            GitCallKind::Version
            | GitCallKind::WorktreeList
            | GitCallKind::ForEachRef
            | GitCallKind::IsShallow
            | GitCallKind::IsBareHub
            | GitCallKind::FilterConfig
            | GitCallKind::IsAncestor
            | GitCallKind::MergeBase
            | GitCallKind::RevListCount
            | GitCallKind::PushDestination
            | GitCallKind::PushUrls => {}
        }
        // The production allowlist and guards, plus exactly the fixture's own config guards
        // (`GitSandbox::config_guards`, slice7-r2 F-2) this suite adds on purpose — nothing else.
        let fixture_guards = estate.sandbox.config_guards();
        for (name, _) in call.env().vars() {
            assert!(
                EXPECTED_ALLOWLIST.iter().any(|allowed| name == allowed)
                    || EXPECTED_GUARDS.iter().any(|(guard, _)| name == guard)
                    || fixture_guards.iter().any(|(guard, _)| name == guard),
                "{name:?} reached a git child"
            );
        }
        for (guard, value) in EXPECTED_GUARDS {
            assert!(
                call.env()
                    .vars()
                    .iter()
                    .any(|(name, set)| name == guard && set == value),
                "{guard} is missing"
            );
        }
    }
}

/// A repository with every configuration key that could make a read-only subcommand start a
/// program configured to a marker-writing script, signed commits in the ranges the probe reads,
/// and a worktree on each side of the base.
struct Hostile {
    repo: PathBuf,
    open: PathBuf,
    merged: PathBuf,
    markers: PathBuf,
}

fn hostile(sandbox: &GitSandbox) -> Hostile {
    let root = sandbox.root();
    let markers = root.join("hostile-markers");
    ok(std::fs::create_dir_all(&markers), "markers");
    let repo = root.join("hostile");
    git(sandbox, root, &["init", "--quiet", &repo.to_string_lossy()]);
    let gpg = fake_gpg(sandbox, &markers.join("gpg-verify"));
    git(
        sandbox,
        &repo,
        &["config", "gpg.program", &gpg.to_string_lossy()],
    );
    git(sandbox, &repo, &["config", "user.signingkey", "fixture"]);
    let signed = |cwd: &Path, file: &str, message: &str| {
        ok(
            sandbox.write(&cwd.join(file), &format!("{file}\n")),
            "write",
        );
        git(sandbox, cwd, &["add", "--", file]);
        git(sandbox, cwd, &["commit", "--quiet", "-S", "-m", message]);
    };
    signed(&repo, "a.txt", "a");
    let open = root.join("hostile-open");
    let merged = root.join("hostile-merged");
    for (branch, path) in [("open", &open), ("merged", &merged)] {
        git(
            sandbox,
            &repo,
            &[
                "worktree",
                "add",
                "--quiet",
                "-b",
                branch,
                &path.to_string_lossy(),
            ],
        );
    }
    signed(&open, "o.txt", "open work");
    signed(&merged, "m.txt", "merged work");
    signed(&repo, "b.txt", "base work");
    git(
        sandbox,
        &repo,
        &["merge", "--quiet", "--no-ff", "--no-edit", "merged"],
    );
    ok(sandbox.write(&open.join("a.txt"), "dirty\n"), "dirty");
    ok(
        sandbox.write(&repo.join(".gitattributes"), "*.txt diff=marker\n"),
        "attributes",
    );
    configure_marker_programs(sandbox, &repo, &markers);
    Hostile {
        repo,
        open,
        merged,
        markers,
    }
}

/// A `gpg.program` that signs (for the fixture's own `commit -S`) and creates `marker` whenever
/// it is asked to verify.
fn fake_gpg(sandbox: &GitSandbox, marker: &Path) -> PathBuf {
    // `agentlemancer_testkit`'s one writer: git execs it while sibling tests fork (`ETXTBSY`).
    let gpg = sandbox.root().join("bin/gpg");
    let script = format!(
        "#!/bin/sh\ncase \" $* \" in *\" -bsau \"*) cat >/dev/null; printf '\\n[GNUPG:] SIG_CREATED ' >&2; \
         printf -- '-----BEGIN PGP SIGNATURE-----\\nfake\\n-----END PGP SIGNATURE-----\\n'; exit 0;; esac\n\
         touch '{}'\nexit 0\n",
        marker.display()
    );
    ok(
        std::fs::create_dir_all(sandbox.root().join("bin")),
        "gpg's folder",
    );
    ok(
        agentlemancer_testkit::write_executable(&gpg, &script),
        "gpg",
    );
    gpg
}

/// Configures every key `ADR-0032`'s audit names to a marker-writing program, signature display
/// on, and trace2 targets in the global config (the only place git reads them), written as a
/// file so no fixture git call runs after them.
fn configure_marker_programs(sandbox: &GitSandbox, repo: &Path, markers: &Path) {
    for (key, script) in [
        ("core.fsmonitor", "fsmonitor"),
        ("diff.external", "diff-external"),
        ("diff.marker.textconv", "textconv"),
        ("diff.marker.command", "diff-command"),
        ("core.pager", "pager"),
        ("pager.diff", "pager-diff"),
        ("pager.log", "pager-log"),
        ("pager.status", "pager-status"),
    ] {
        let path = sandbox.root().join("bin").join(script);
        ok(
            sandbox.marker_script(&path, &markers.join(script), "cat"),
            script,
        );
        git(sandbox, repo, &["config", key, &path.to_string_lossy()]);
    }
    git(sandbox, repo, &["config", "log.showSignature", "true"]);
    let global = sandbox.home().join(".gitconfig");
    let mut config = ok(std::fs::read_to_string(&global), "global config");
    config.push_str("[trace2]\n");
    for (key, target) in [
        ("eventTarget", "trace2-event"),
        ("normalTarget", "trace2-normal"),
        ("perfTarget", "trace2-perf"),
    ] {
        let _ = writeln!(config, "\t{key} = {}", markers.join(target).display());
    }
    ok(std::fs::write(&global, config), "trace2 targets");
}

fn hostile_answers<R: GitRunner>(
    probe: &WorktreeProbe<R>,
    hostile: &Hostile,
) -> (RefsReport, ChamberFactReport, ChamberFactReport) {
    let refs = probe.probe_refs(&hostile.repo, AT);
    let open = facts_at(probe, &refs, &hostile.open);
    let merged = facts_at(probe, &refs, &hostile.merged);
    (refs, open, merged)
}

fn marker_files(markers: &Path) -> BTreeSet<String> {
    ok(std::fs::read_dir(markers), "markers")
        .filter_map(Result::ok)
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .collect()
}

#[test]
fn no_configured_program_runs_and_no_inherited_variable_changes_an_answer() {
    let dir = temp();
    let sandbox = ok(GitSandbox::new(dir.path()), "sandbox");
    let hostile = hostile(&sandbox);
    let clean = hostile_answers(&real(&sandbox), &hostile);

    let mut parent = sandbox.parent_env();
    for name in ["GIT_TRACE", "GIT_TRACE_PERFORMANCE", "GIT_TRACE_SETUP"] {
        parent.push((
            OsString::from(name),
            hostile.markers.join(name).into_os_string(),
        ));
    }
    parent.push((
        OsString::from("GIT_DIR"),
        sandbox.root().join("elsewhere").into_os_string(),
    ));
    let polluted_probe = WorktreeProbe::new(
        ProcessGitRunner::on_path(),
        fixture_env(&sandbox, parent.clone()),
    );
    let polluted = hostile_answers(&polluted_probe, &hostile);

    assert_eq!(
        marker_files(&hostile.markers),
        BTreeSet::new(),
        "no configured program ran and no trace file was written"
    );
    assert_eq!(
        polluted, clean,
        "an inherited GIT_* variable changes no answer"
    );
    let (_, open, merged) = clean;
    assert_eq!(known(&open.facts.merge, "open"), MergeState::Unmerged);
    assert_eq!(known(&open.facts.changed, "open dirty"), 1);
    assert_eq!(known(&open.facts.lines, "open lines"), (1, 0));
    assert_eq!(
        known(&merged.facts.merge, "merged via a signed reflog"),
        MergeState::Merged
    );

    // Control: the same environment without the guards, running plain status and log, does
    // reach the configured programs and trace targets, so the markers above were reachable.
    parent.retain(|(name, _)| name != "GIT_DIR");
    for (cwd, args) in [
        (&hostile.open, ["status", "--porcelain"].as_slice()),
        (&hostile.repo, ["log"].as_slice()),
    ] {
        // Without the probe's production guards, but never the installation's config.
        let output = ok(
            Command::new("git")
                .env_clear()
                .envs(parent.iter().cloned())
                .envs(sandbox.config_guards())
                .current_dir(cwd)
                .args(args)
                .output(),
            "unguarded git",
        );
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
    }
    let reached = marker_files(&hostile.markers);
    for marker in ["fsmonitor", "gpg-verify", "trace2-event", "GIT_TRACE"] {
        assert!(
            reached.contains(marker),
            "control: {marker} was live, got {reached:?}"
        );
    }
}

#[test]
fn graph_answers_are_unknown_while_shallow_and_known_once_unshallowed() {
    let dir = temp();
    let estate = built_estate(&dir);
    let sandbox = &estate.sandbox;
    let root = sandbox.root();
    let probe = real(sandbox);

    let shallow = root.join("shallow");
    git(
        sandbox,
        root,
        &[
            "clone",
            "--quiet",
            "--depth",
            "1",
            "--no-single-branch",
            &format!("file://{}", estate.remote.display()),
            &shallow.to_string_lossy(),
        ],
    );
    let side = root.join("shallow-side");
    git(
        sandbox,
        &shallow,
        &[
            "worktree",
            "add",
            "--quiet",
            "-b",
            estate::PUBLISHED,
            &side.to_string_lossy(),
            &format!("origin/{}", estate::PUBLISHED),
        ],
    );
    let refs = probe.probe_refs(&shallow, AT);
    assert!(known(&refs.shallow, "shallow"));
    let base_row = facts_at(&probe, &refs, &shallow);
    assert_eq!(
        base_row.facts.merge,
        GitAnswer::NotApplicable(Inapplicable::IsTheBase)
    );
    assert!(
        unknown_reason(&base_row.in_base, "the base row while shallow").contains("shallow clone")
    );
    let report = facts_at(&probe, &refs, &side);
    for answer in [
        unknown_reason(&report.facts.merge, "merge"),
        unknown_reason(&report.facts.lines, "lines"),
        unknown_reason(&report.in_base, "in_base"),
    ] {
        assert!(answer.contains("shallow clone"), "{answer}");
    }
    assert_eq!(
        known(&report.facts.untracked, "status is not a graph answer"),
        0
    );
    let tips_before = branch(&refs, estate::PUBLISHED).tip.clone();
    git(sandbox, &shallow, &["fetch", "--quiet", "--unshallow"]);
    let refs = probe.probe_refs(&shallow, AT);
    assert_eq!(
        branch(&refs, estate::PUBLISHED).tip,
        tips_before,
        "unchanged tips"
    );
    let report = facts_at(&probe, &refs, &side);
    assert!(!known(&report.in_base, "after unshallow"));
    assert_eq!(
        known(&report.facts.merge, "after unshallow"),
        MergeState::Unmerged
    );
}

#[test]
fn replace_refs_and_grafts_do_not_move_an_ancestry_answer() {
    let dir = temp();
    let estate = built_estate(&dir);
    let sandbox = &estate.sandbox;
    let probe = real(sandbox);

    // `unmerged`'s tip is not in main. A replace ref and, separately, a graft would make main's
    // tip a descendant of it; neither changes the answer.
    let refs = probe.probe_refs(&estate.repo, AT);
    let worktree = estate.worktree(estate::UNMERGED);
    let baseline = facts_at(&probe, &refs, &worktree);
    assert!(!known(&baseline.in_base, "baseline"));
    let main = rev(sandbox, &estate.repo, "main");
    let unmerged = rev(sandbox, &estate.repo, estate::UNMERGED);
    let ancestry = || {
        let mut command = Command::new("git");
        command
            .env_clear()
            .envs(sandbox.parent_env())
            .envs(sandbox.config_guards())
            .arg("-C")
            .arg(&estate.repo)
            .args(["merge-base", "--is-ancestor", &unmerged, &main]);
        ok(command.status(), "raw ancestry").code()
    };

    let tree = git(sandbox, &estate.repo, &["rev-parse", "main^{tree}"]);
    let fake = git(
        sandbox,
        &estate.repo,
        &["commit-tree", &tree, "-p", &unmerged, "-m", "fake"],
    );
    git(sandbox, &estate.repo, &["replace", &main, &fake]);
    assert_eq!(
        ancestry(),
        Some(0),
        "control: the replace ref flips raw ancestry"
    );
    let replaced = facts_at(&probe, &refs, &worktree);
    assert_eq!(replaced.in_base, baseline.in_base);
    assert_eq!(replaced.facts.merge, baseline.facts.merge);
    git(sandbox, &estate.repo, &["replace", "-d", &main]);

    ok(
        sandbox.write(
            &estate.repo.join(".git/info/grafts"),
            &format!("{main} {unmerged}\n"),
        ),
        "grafts",
    );
    assert_eq!(ancestry(), Some(0), "control: the graft flips raw ancestry");
    let grafted = facts_at(&probe, &refs, &worktree);
    assert_eq!(grafted.in_base, baseline.in_base);
    assert_eq!(grafted.facts.merge, baseline.facts.merge);
}

/// slice7-r2 F-2: this suite's probe reads neither the installation's system config nor any
/// global config but the sandbox's. A `git` shim first on `PATH` points `GIT_CONFIG_SYSTEM` at a
/// malformed config unless `GIT_CONFIG_NOSYSTEM=1`: the guarded probe still lists the estate,
/// and the control — the same environment without the fixture guards — cannot.
#[cfg(unix)]
#[test]
fn the_suites_probe_never_reads_the_installations_system_config() {
    let dir = temp();
    let estate = built_estate(&dir);
    let sandbox = &estate.sandbox;
    let real = std::env::var_os("PATH")
        .iter()
        .flat_map(std::env::split_paths)
        .map(|folder| folder.join("git"))
        .find(|candidate| candidate.is_file())
        .unwrap_or_else(|| panic!("a git on PATH"));
    let shim_dir = dir.path().join("hostile-bin");
    ok(std::fs::create_dir_all(&shim_dir), "the shim's folder");
    let config = dir.path().join("hostile-system.gitconfig");
    ok(
        std::fs::write(&config, "[unterminated\n"),
        "the hostile config",
    );
    let shim = shim_dir.join("git");
    ok(
        agentlemancer_testkit::write_executable(
            &shim,
            &format!(
                "#!/bin/sh\nif [ \"${{GIT_CONFIG_NOSYSTEM-}}\" != 1 ]; then\n\
                 \tGIT_CONFIG_SYSTEM='{}'\n\texport GIT_CONFIG_SYSTEM\nfi\nexec '{}' \"$@\"\n",
                config.display(),
                real.display()
            ),
        ),
        "the shim",
    );
    let parent: Vec<(OsString, OsString)> = sandbox
        .parent_env()
        .into_iter()
        .map(|(name, value)| {
            if name == "PATH" {
                let mut path = shim_dir.clone().into_os_string();
                path.push(":");
                path.push(value);
                (name, path)
            } else {
                (name, value)
            }
        })
        .collect();

    let guarded = WorktreeProbe::new(
        ProcessGitRunner::on_path(),
        fixture_env(sandbox, parent.clone()),
    );
    assert!(
        guarded
            .probe_refs(&estate.repo, ElapsedMillis::new(1))
            .listing
            .is_ok(),
        "the guarded probe lists the estate past a malformed system config"
    );
    let unguarded = WorktreeProbe::new(ProcessGitRunner::on_path(), ChildEnv::from_parent(parent));
    let refused = unguarded
        .probe_refs(&estate.repo, ElapsedMillis::new(1))
        .listing;
    assert!(
        matches!(&refused, Err(failure) if failure.found.contains("bad config")),
        "control: without the guards the shim's system config is read: {refused:?}"
    );
}

/// slice7-r3 F-2: no git child anywhere in this suite — probe, recorded replay or raw control —
/// reads the installation's system config. The suite's other tests are re-run as a child with a
/// `git` shim first on `PATH` that points `GIT_CONFIG_SYSTEM` at a malformed config unless
/// `GIT_CONFIG_NOSYSTEM=1`; every one of them must still pass.
#[cfg(unix)]
#[test]
fn every_test_of_this_suite_passes_with_a_malformed_system_config() {
    const NAME: &str = "every_test_of_this_suite_passes_with_a_malformed_system_config";

    let dir = temp();
    let real = std::env::var_os("PATH")
        .iter()
        .flat_map(std::env::split_paths)
        .map(|folder| folder.join("git"))
        .find(|candidate| candidate.is_file())
        .unwrap_or_else(|| panic!("a git on PATH"));
    let shim_dir = dir.path().join("hostile-bin");
    ok(std::fs::create_dir_all(&shim_dir), "the shim's folder");
    let config = dir.path().join("hostile-system.gitconfig");
    ok(
        std::fs::write(&config, "[unterminated\n"),
        "the hostile config",
    );
    let used = dir.path().join("shim-ran");
    let shim = shim_dir.join("git");
    ok(
        agentlemancer_testkit::write_executable(
            &shim,
            &format!(
                "#!/bin/sh\necho ran >> '{}'\nif [ \"${{GIT_CONFIG_NOSYSTEM-}}\" != 1 ]; then\n\
                 \tGIT_CONFIG_SYSTEM='{}'\n\texport GIT_CONFIG_SYSTEM\nfi\nexec '{}' \"$@\"\n",
                used.display(),
                config.display(),
                real.display()
            ),
        ),
        "the shim",
    );
    let mut path = shim_dir.into_os_string();
    path.push(":");
    path.push(std::env::var_os("PATH").unwrap_or_default());

    // A cleared environment with every root bound under this test's own directory (slice7-r4
    // F-1): nothing the test process inherited reaches the re-run suite but `PATH`.
    let roots = dir.path().join("roots");
    let mut command = Command::new(ok(std::env::current_exe(), "this test binary"));
    command
        .args(["--skip", NAME, "--test-threads=1"])
        .env_clear()
        .env("PATH", path);
    for name in [
        "HOME",
        "XDG_CONFIG_HOME",
        "XDG_DATA_HOME",
        "XDG_STATE_HOME",
        "XDG_CACHE_HOME",
        "XDG_RUNTIME_DIR",
        "PI_CODING_AGENT_DIR",
        "AGENTLEMANCER_DATA_DIR",
        "TMPDIR",
    ] {
        let root = roots.join(name.to_lowercase());
        ok(std::fs::create_dir_all(&root), "a private root");
        command.env(name, root);
    }
    let output = ok(command.output(), "re-running the suite");
    let said = String::from_utf8_lossy(&output.stdout);
    assert!(
        output.status.success(),
        "a test of this suite read the installation's system config:\n{said}\n{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(
        said.contains(" 0 failed") && !said.contains(" 0 passed"),
        "{said}"
    );
    assert!(
        used.exists(),
        "control: the suite's git children went through the shim"
    );
}

// ---------------------------------------------------------------------------------------------
// Arc 16 slice 5 (`ADR-0034`, R44, R45): where a branch's push goes, asked of git itself
// inside the branch's worktree. Remotes are configured and never contacted; remote-tracking refs
// are written with `update-ref`. Every resolution is proven read-only: no byte, mode or mtime
// under the sandbox changes across it.

/// One repository on `main` with one commit, in its own sandbox.
struct PushEstate {
    _dir: tempfile::TempDir,
    sandbox: GitSandbox,
    repo: PathBuf,
    probe: WorktreeProbe<ProcessGitRunner>,
}

impl PushEstate {
    fn new() -> Self {
        let dir = temp();
        let sandbox = ok(GitSandbox::new(&dir.path().join("sandbox")), "a sandbox");
        let repo = sandbox.root().join("repo");
        git(&sandbox, sandbox.root(), &["init", "--quiet", "repo"]);
        ok(sandbox.commit_file(&repo, "a", "a\n", "first"), "a commit");
        let probe = real(&sandbox);
        Self {
            _dir: dir,
            sandbox,
            repo,
            probe,
        }
    }

    fn git(&self, cwd: &Path, args: &[&str]) -> String {
        git(&self.sandbox, cwd, args)
    }

    /// `git <args>` in the main checkout.
    fn here(&self, args: &[&str]) -> String {
        self.git(&self.repo, args)
    }

    /// `branch` (checked out at `cwd`, or a plain branch) tracks `remote`'s `merge`, and the
    /// remote-tracking ref `tracking` exists at `HEAD` — written locally, never fetched.
    fn tracks(&self, branch: &str, remote: &str, merge: &str, tracking: &str) {
        self.here(&["config", &format!("branch.{branch}.remote"), remote]);
        self.here(&[
            "config",
            &format!("branch.{branch}.merge"),
            &format!("refs/heads/{merge}"),
        ]);
        self.here(&["update-ref", tracking, "HEAD"]);
    }

    /// R44's resolution of `branch` inside `worktree`, with every file under the sandbox
    /// unchanged across it.
    fn resolve(&self, worktree: &Path, branch: &str) -> Result<ResolvedPush, GhUnknown> {
        let before = snapshot(self.sandbox.root());
        let resolved = self.probe.resolve_push(
            worktree,
            &BranchName::new(branch.to_owned()),
            &GithubHosts::default(),
        );
        let after = snapshot(self.sandbox.root());
        let changed: Vec<&PathBuf> = after
            .iter()
            .filter(|(path, value)| before.get(*path) != Some(*value))
            .map(|(path, _)| path)
            .chain(before.keys().filter(|path| !after.contains_key(*path)))
            .collect();
        assert_eq!(
            changed,
            Vec::<&PathBuf>::new(),
            "resolving {branch} changed nothing"
        );
        resolved
    }
}

fn pushes(remote: &str, pushed: &str, owner: &str, name: &str) -> ResolvedPush {
    ResolvedPush {
        remote: RemoteName::new(remote.to_owned()),
        pushed_branch: BranchName::new(pushed.to_owned()),
        repo: GithubRepo {
            host: GithubHost::github_com(),
            owner: owner.to_owned(),
            name: name.to_owned(),
        },
    }
}

const COMMON: &str = "https://github.com/common/project.git";

#[test]
fn git_names_the_push_destination_under_simple_upstream_and_current() {
    let estate = PushEstate::new();
    estate.here(&["remote", "add", "origin", COMMON]);
    estate.here(&[
        "remote",
        "add",
        "fork",
        "git@github.com:contributor/fork.git",
    ]);
    estate.tracks("main", "origin", "main", "refs/remotes/origin/main");
    for name in ["nopush", "ren", "tri"] {
        estate.here(&["branch", name]);
    }
    estate.tracks(
        "ren",
        "origin",
        "other-name",
        "refs/remotes/origin/other-name",
    );
    estate.tracks("tri", "origin", "tri", "refs/remotes/origin/tri");
    estate.here(&["config", "branch.tri.pushRemote", "fork"]);
    let repo = estate.repo.clone();

    // `push.default` unset: `simple`.
    assert_eq!(
        estate.resolve(&repo, "main"),
        Ok(pushes("origin", "main", "common", "project")),
        "an upstream under simple"
    );
    assert_eq!(
        estate.resolve(&repo, "nopush"),
        Err(GhUnknown::NoPushDestination),
        "no upstream under simple: git names no destination"
    );
    assert_eq!(
        estate.resolve(&repo, "ren"),
        Err(GhUnknown::NoPushDestination),
        "simple refuses a differently named upstream"
    );
    assert_eq!(
        estate.resolve(&repo, "tri"),
        Err(GhUnknown::NoPushDestination),
        "a triangular branch under simple"
    );

    estate.here(&["config", "push.default", "upstream"]);
    assert_eq!(
        estate.resolve(&repo, "ren"),
        Ok(pushes("origin", "other-name", "common", "project")),
        "a renamed upstream under upstream: the PR head is the remote-side name"
    );

    estate.here(&["config", "push.default", "current"]);
    assert_eq!(
        estate.resolve(&repo, "ren"),
        Err(GhUnknown::PushBranchUnnamed),
        "the same branch under current: never assumed to keep its local name"
    );
    assert_eq!(
        estate.resolve(&repo, "tri"),
        Err(GhUnknown::PushBranchUnnamed),
        "a triangular branch under current"
    );
}

#[test]
fn the_pushed_branch_comes_from_gits_fields_never_from_a_remapped_tracking_ref() {
    let estate = PushEstate::new();
    estate.here(&["remote", "add", "origin", COMMON]);
    let repo = estate.repo.clone();

    // r9 F-1: a prefix fetch mapping.
    estate.here(&[
        "config",
        "remote.origin.fetch",
        "+refs/heads/*:refs/remotes/origin/prefix/*",
    ]);
    estate.tracks("main", "origin", "main", "refs/remotes/origin/prefix/main");
    assert_eq!(
        estate.resolve(&repo, "main"),
        Ok(pushes("origin", "main", "common", "project")),
        "main, never prefix/main"
    );

    // An explicit push refspec names the pushed branch under every `push.default`.
    estate.here(&[
        "config",
        "remote.origin.push",
        "refs/heads/main:refs/heads/actual-head",
    ]);
    for default in ["simple", "current", "upstream"] {
        estate.here(&["config", "push.default", default]);
        assert_eq!(
            estate.resolve(&repo, "main"),
            Ok(pushes("origin", "actual-head", "common", "project")),
            "{default}"
        );
    }
    estate.here(&["config", "--unset", "remote.origin.push"]);
    estate.here(&["config", "--unset", "push.default"]);

    // A one-branch mapping onto another tracking name.
    estate.here(&[
        "config",
        "remote.origin.fetch",
        "+refs/heads/main:refs/remotes/origin/not-main",
    ]);
    estate.here(&["update-ref", "refs/remotes/origin/not-main", "HEAD"]);
    assert_eq!(
        estate.resolve(&repo, "main"),
        Ok(pushes("origin", "main", "common", "project")),
        "main, never not-main"
    );
}

#[test]
fn a_deleted_branch_is_gone_even_while_a_descendant_branch_exists() {
    let estate = PushEstate::new();
    estate.here(&["remote", "add", "origin", COMMON]);
    estate.here(&["branch", "parent"]);
    estate.tracks("parent", "origin", "parent", "refs/remotes/origin/parent");
    let repo = estate.repo.clone();
    assert_eq!(
        estate.resolve(&repo, "parent"),
        Ok(pushes("origin", "parent", "common", "project")),
        "control: the branch answers while it exists"
    );

    // r9 F-2: `parent` deleted, `parent/child` created with a destination of its own.
    estate.here(&["branch", "-D", "parent"]);
    estate.here(&["update-ref", "-d", "refs/remotes/origin/parent"]);
    estate.here(&["branch", "parent/child"]);
    estate.tracks(
        "parent/child",
        "origin",
        "parent/child",
        "refs/remotes/origin/parent/child",
    );
    assert_eq!(
        estate.resolve(&repo, "parent"),
        Err(GhUnknown::BranchGone),
        "never parent/child's destination"
    );
    assert_eq!(
        estate.resolve(&repo, "parent/child"),
        Ok(pushes("origin", "parent/child", "common", "project"))
    );
}

#[test]
fn a_worktrees_own_push_url_is_read_inside_it_and_a_sibling_reads_the_common_one() {
    let estate = PushEstate::new();
    estate.here(&["remote", "add", "origin", COMMON]);
    estate.here(&["config", "extensions.worktreeConfig", "true"]);
    let root = estate.sandbox.root().to_path_buf();
    let feat = root.join("wt-feat");
    let other = root.join("wt-other");
    let ob = root.join("wt-ob");
    for (path, branch) in [(&feat, "feat"), (&other, "other"), (&ob, "ob")] {
        estate.here(&[
            "worktree",
            "add",
            "--quiet",
            "-b",
            branch,
            &path.display().to_string(),
        ]);
        estate.tracks(
            branch,
            "origin",
            branch,
            &format!("refs/remotes/origin/{branch}"),
        );
    }
    estate.git(
        &feat,
        &[
            "config",
            "--worktree",
            "remote.origin.pushurl",
            "https://github.com/contributor/wtonly.git",
        ],
    );
    let included = root.join("onbranch.gitconfig");
    ok(
        std::fs::write(
            &included,
            "[remote \"origin\"]\n\tpushurl = https://github.com/onbranch/included.git\n",
        ),
        "the included config",
    );
    estate.here(&[
        "config",
        "includeIf.onbranch:ob.path",
        &included.display().to_string(),
    ]);

    assert_eq!(
        estate.resolve(&feat, "feat"),
        Ok(pushes("origin", "feat", "contributor", "wtonly")),
        "config.worktree, read inside its worktree"
    );
    assert_eq!(
        estate.resolve(&other, "other"),
        Ok(pushes("origin", "other", "common", "project")),
        "the sibling reads the common URL"
    );
    assert_eq!(
        estate.resolve(&estate.repo, "feat"),
        Ok(pushes("origin", "feat", "common", "project")),
        "control: asked from the main checkout, git gives another answer — so the lane asks \
         inside the branch's own worktree"
    );
    assert_eq!(
        estate.resolve(&ob, "ob"),
        Ok(pushes("origin", "ob", "onbranch", "included")),
        "includeIf onbranch, evaluated by git for the worktree's branch"
    );
    assert_eq!(
        estate.resolve(&other, "ob"),
        Ok(pushes("origin", "ob", "common", "project")),
        "control: the same branch asked where another is checked out"
    );
}

#[test]
fn git_applies_url_rewrites_and_every_push_url_counts() {
    let estate = PushEstate::new();
    let repo = estate.repo.clone();
    estate.here(&["remote", "add", "short", "gh:someone/short.git"]);
    estate.here(&["config", "url.https://github.com/.insteadOf", "gh:"]);
    estate.here(&["branch", "s"]);
    estate.tracks("s", "short", "s", "refs/remotes/short/s");
    assert_eq!(
        estate.resolve(&repo, "s"),
        Ok(pushes("short", "s", "someone", "short")),
        "insteadOf"
    );

    estate.here(&["remote", "add", "rw", "https://example.invalid/x.git"]);
    estate.here(&[
        "config",
        "url.https://github.com/rewritten/.pushInsteadOf",
        "https://example.invalid/",
    ]);
    estate.here(&["branch", "r"]);
    estate.tracks("r", "rw", "r", "refs/remotes/rw/r");
    assert_eq!(
        estate.resolve(&repo, "r"),
        Ok(pushes("rw", "r", "rewritten", "x")),
        "pushInsteadOf"
    );

    estate.here(&["remote", "add", "two", "https://github.com/one/project.git"]);
    estate.here(&[
        "config",
        "--add",
        "remote.two.pushurl",
        "https://github.com/one/project.git",
    ]);
    estate.here(&[
        "config",
        "--add",
        "remote.two.pushurl",
        "https://github.com/two/project.git",
    ]);
    estate.here(&["branch", "t"]);
    estate.tracks("t", "two", "t", "refs/remotes/two/t");
    assert_eq!(
        estate.resolve(&repo, "t"),
        Err(GhUnknown::AmbiguousPushUrls {
            remote: RemoteName::new("two".to_owned())
        }),
        "two push URLs naming two repositories"
    );

    estate.here(&["remote", "add", "team/up", "https://github.com/team/up.git"]);
    estate.here(&["branch", "slashy"]);
    estate.tracks("slashy", "team/up", "slashy", "refs/remotes/team/up/slashy");
    assert_eq!(
        estate.resolve(&repo, "slashy"),
        Ok(pushes("team/up", "slashy", "team", "up")),
        "a remote named with a slash"
    );

    estate.here(&["remote", "add", "lan", "ssh://someone@192.0.2.30/srv/x.git"]);
    estate.here(&["branch", "l"]);
    estate.tracks("l", "lan", "l", "refs/remotes/lan/l");
    assert!(
        matches!(
            estate.resolve(&repo, "l"),
            Err(GhUnknown::NotGitHub { ref host, .. }) if host.as_str() == "192.0.2.30"
        ),
        "a LAN remote is not on github.com, and its user is not kept"
    );
}

/// slice5-r2 F-2: two real bare repositories, `push` and `push.git`, as one remote's push URLs
/// (one as a path, one as a `file://` URL) are two repositories; the same one spelled both ways
/// is one.
#[test]
fn two_local_bare_repositories_named_push_and_push_dot_git_are_ambiguous() {
    let estate = PushEstate::new();
    let root = estate.sandbox.root().to_path_buf();
    let plain = root.join("push");
    let dotted = root.join("push.git");
    for bare in [&plain, &dotted] {
        estate.git(
            &root,
            &["init", "--bare", "--quiet", &bare.display().to_string()],
        );
    }
    estate.here(&["remote", "add", "origin", &dotted.display().to_string()]);
    estate.tracks("main", "origin", "main", "refs/remotes/origin/main");
    let repo = estate.repo.clone();
    let push_urls = |urls: [String; 2]| {
        let _ = estate
            .sandbox
            .git_output(&repo, &["config", "--unset-all", "remote.origin.pushurl"]);
        for url in urls {
            estate.here(&["config", "--add", "remote.origin.pushurl", &url]);
        }
    };

    push_urls([
        dotted.display().to_string(),
        format!("file://{}", plain.display()),
    ]);
    assert_eq!(
        estate.resolve(&repo, "main"),
        Err(GhUnknown::AmbiguousPushUrls {
            remote: RemoteName::new("origin".to_owned())
        }),
        "push.git and push are two repositories"
    );

    push_urls([
        dotted.display().to_string(),
        format!("file://{}", dotted.display()),
    ]);
    assert!(
        matches!(
            estate.resolve(&repo, "main"),
            Err(GhUnknown::NotGitHub { ref host, .. }) if host.as_str() == "a local path"
        ),
        "control: one repository as a path and as its file URL"
    );
}

/// slice5-r3 F-2: the same two directories `push` and `push.git` as one ssh host's push URLs
/// are two repositories too (no ssh connection is made: `remote get-url` only reads config);
/// one of them spelled with another user and a trailing `/` is one.
#[test]
fn two_ssh_push_urls_naming_push_and_push_dot_git_on_one_host_are_ambiguous() {
    let estate = PushEstate::new();
    let root = estate.sandbox.root().to_path_buf();
    let plain = root.join("push");
    let dotted = root.join("push.git");
    for bare in [&plain, &dotted] {
        estate.git(
            &root,
            &["init", "--bare", "--quiet", &bare.display().to_string()],
        );
    }
    let ssh = |user: &str, dir: &Path, tail: &str| {
        format!("ssh://{user}@lan.invalid{}{tail}", dir.display())
    };
    estate.here(&["remote", "add", "origin", &ssh("git", &dotted, "")]);
    estate.tracks("main", "origin", "main", "refs/remotes/origin/main");
    let repo = estate.repo.clone();
    let push_urls = |urls: [String; 2]| {
        let _ = estate
            .sandbox
            .git_output(&repo, &["config", "--unset-all", "remote.origin.pushurl"]);
        for url in urls {
            estate.here(&["config", "--add", "remote.origin.pushurl", &url]);
        }
    };

    push_urls([ssh("git", &plain, ""), ssh("git", &dotted, "")]);
    assert_eq!(
        estate.resolve(&repo, "main"),
        Err(GhUnknown::AmbiguousPushUrls {
            remote: RemoteName::new("origin".to_owned())
        }),
        "push and push.git on one ssh host are two repositories"
    );

    push_urls([ssh("git", &dotted, ""), ssh("alice", &dotted, "/")]);
    assert!(
        matches!(
            estate.resolve(&repo, "main"),
            Err(GhUnknown::NotGitHub { ref host, .. }) if host.as_str() == "lan.invalid"
        ),
        "control: one directory, another user and a trailing slash"
    );
}

#[test]
fn a_removed_worktree_folder_is_unresolved() {
    let estate = PushEstate::new();
    estate.here(&["remote", "add", "origin", COMMON]);
    let gone = estate.sandbox.root().join("wt-gone");
    estate.here(&[
        "worktree",
        "add",
        "--quiet",
        "-b",
        "gone",
        &gone.display().to_string(),
    ]);
    estate.tracks("gone", "origin", "gone", "refs/remotes/origin/gone");
    assert_eq!(
        estate.resolve(&gone, "gone"),
        Ok(pushes("origin", "gone", "common", "project")),
        "control: it answers while the folder is there"
    );
    ok(
        std::fs::remove_dir_all(&gone),
        "removing the worktree folder",
    );
    assert_eq!(
        estate.resolve(&gone, "gone"),
        Err(GhUnknown::PushUnresolved)
    );
}

#[test]
fn the_two_push_calls_carry_the_builders_guards_and_run_in_the_asked_worktree() {
    let estate = PushEstate::new();
    estate.here(&["remote", "add", "origin", COMMON]);
    estate.tracks("main", "origin", "main", "refs/remotes/origin/main");
    let probe = recording(&estate.sandbox);
    assert_eq!(
        probe.resolve_push(
            &estate.repo,
            &BranchName::new("main".to_owned()),
            &GithubHosts::default()
        ),
        Ok(pushes("origin", "main", "common", "project"))
    );
    let calls = probe.runner().calls.borrow();
    let argvs: Vec<Vec<String>> = calls
        .iter()
        .map(|call| {
            call.argv()
                .iter()
                .map(|arg| arg.to_string_lossy().into_owned())
                .collect()
        })
        .collect();
    let repo = estate.repo.display().to_string();
    let leading: Vec<String> = ["-C", repo.as_str()]
        .into_iter()
        .chain(EXPECTED_LEADING)
        .map(str::to_owned)
        .collect();
    let with = |rest: &[&str]| -> Vec<String> {
        leading
            .iter()
            .cloned()
            .chain(rest.iter().map(|arg| (*arg).to_owned()))
            .collect()
    };
    assert_eq!(
        argvs,
        vec![
            with(&[
                "for-each-ref",
                "--format=%(refname)%00%(push)%00%(push:remotename)%00%(push:remoteref)\
                 %00%(upstream)%00%(upstream:remotename)%00%(upstream:remoteref)",
                "refs/heads/main",
            ]),
            with(&["remote", "get-url", "--push", "--all", "--", "origin"]),
        ]
    );
    assert_eq!(
        calls.iter().map(GitCall::kind).collect::<Vec<_>>(),
        vec![GitCallKind::PushDestination, GitCallKind::PushUrls]
    );
}
