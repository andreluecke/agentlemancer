//! What agentlemancer knows about a worktree branch on GitHub: its pull request and the checks on
//! that pull request's last commit (`ADR-0034`).
//!
//! Pure, like [`crate::git_facts`]: no I/O, no clock. It parses agentlemancer's own inputs — the two
//! read-only git calls that name a branch's push destination (R44, R45) — matches
//! GitHub's candidate pull requests to a branch (R13), decides whether a worktree row can be
//! asked at all (R25), and groups check counts. The `gh` adapter
//! (`agentlemancer_system::github`) turns `gh`'s answer into the values here; the lane that schedules
//! the calls lives in the binary.
//!
//! **Every answer can be unknown, with a fixed reason** ([`GhUnknown`]). git's and `gh`'s own
//! stderr never reaches a value here: a reason is agentlemancer's words for a class of outcome, and
//! the foreign text that GitHub does return (a pull request's URL, a non-GitHub host) is minted
//! inert at the parse.

use std::collections::{BTreeMap, BTreeSet};

use crate::domain::{
    Chamber, ChamberId, CryptId, InertText, ListingProvenance, Location, Timestamp, TreeKind,
};
use crate::git_facts::{BranchName, GitAnswer, GitFailure, Oid, RemoteName};
use crate::reconcile::Derived;
use crate::tick_schedule::ElapsedMillis;

/// How long the adapter lets one `gh` call run before it kills the process group (`gh`'s own
/// limit is 60 s; GitHub's server gives up at 10 s).
pub const GH_CALL_TIMEOUT_MILLIS: u64 = 10_000;

/// How many candidate pull requests one connection asks for, newest first (R13).
pub const PR_CANDIDATES_PER_BRANCH: u8 = 5;

/// How long one branch's answer stands before it is asked again (R15), unless its tips or its
/// worktree's branch epoch say it is out of date sooner (R23, R46).
pub const GH_TTL_MILLIS: u64 = 60_000;

/// The least time between two `gh` call starts (R15): the lane's only cadence. Push-destination
/// resolutions are local git calls and wait for no gap.
pub const GH_CALL_GAP_MILLIS: u64 = 1_000;

/// The clock bound of one resolution step: the driver starts no further resolution once this
/// much time has passed since the step began, and the rest are resolved by the next step (like
/// the fact lane's deadline, `ADR-0032`).
pub const GH_RESOLVE_BUDGET_MILLIS: u64 = 2_000;

/// Below this many points left in GitHub's rate-limit window, no call starts until the window
/// resets (R15).
pub const GH_RATE_FLOOR: u32 = 100;

/// The most branches one `gh` call names.
pub const GH_BRANCHES_PER_CALL: usize = 32;

/// The host that is a GitHub host whatever `config.toml` says; every other GitHub host is a
/// GitHub Enterprise Server host named in `[github] hosts` (`ADR-0048`).
pub const GITHUB_COM: &str = "github.com";

/// A GitHub host agentlemancer asks: [`GITHUB_COM`], or a GitHub Enterprise Server host named in
/// `config.toml`'s `[github] hosts` (`ADR-0048`). A bare hostname in ASCII lower case, so two
/// spellings of one host are one value; never a scheme, a user, a port or a path.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct GithubHost(String);

impl GithubHost {
    /// `github.com`.
    #[must_use]
    pub fn github_com() -> Self {
        Self(GITHUB_COM.to_owned())
    }

    /// A `[github] hosts` entry read as a bare hostname: ASCII letters, digits, `-` and `.`
    /// between non-empty labels, stored lower-cased.
    ///
    /// # Errors
    ///
    /// The first [`HostRefusal`] the entry meets, in the order the variants are declared.
    pub fn parse(entry: &str) -> Result<Self, HostRefusal> {
        if entry.is_empty() {
            return Err(HostRefusal::Empty);
        }
        if entry.chars().any(char::is_whitespace) {
            return Err(HostRefusal::Whitespace);
        }
        if entry.contains("://") {
            return Err(HostRefusal::Scheme);
        }
        if entry.contains('@') {
            return Err(HostRefusal::User);
        }
        if entry.contains('/') {
            return Err(HostRefusal::Path);
        }
        if entry.contains(':') {
            return Err(HostRefusal::Port);
        }
        let hostname = entry
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.'))
            && entry.split('.').all(|label| !label.is_empty());
        if !hostname {
            return Err(HostRefusal::Character);
        }
        Ok(Self(entry.to_ascii_lowercase()))
    }

    /// The hostname, lower case.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// Whether this is `github.com`, which every surface leaves unnamed.
    #[must_use]
    pub fn is_github_com(&self) -> bool {
        self.0 == GITHUB_COM
    }
}

/// Why a `[github] hosts` entry is not a bare hostname ([`GithubHost::parse`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HostRefusal {
    /// The entry is the empty string.
    Empty,
    /// The entry holds whitespace.
    Whitespace,
    /// The entry is a URL (`https://…`).
    Scheme,
    /// The entry names a user (`git@…`).
    User,
    /// The entry has a path (`…/…`).
    Path,
    /// The entry has a port (`…:8443`).
    Port,
    /// The entry holds a character a hostname cannot, or an empty label.
    Character,
}

impl HostRefusal {
    /// What is wrong, as the config refusal says it after the entry.
    #[must_use]
    pub const fn words(self) -> &'static str {
        match self {
            Self::Empty => "it is empty",
            Self::Whitespace => "it holds whitespace",
            Self::Scheme => "it has a scheme (write the host alone, without `https://`)",
            Self::User => "it names a user (`@`)",
            Self::Path => "it has a path (`/`)",
            Self::Port => "it has a port (`:`)",
            Self::Character => "it is not a hostname (letters, digits, `-` and `.` only)",
        }
    }
}

/// The hosts a push URL is read as GitHub on: `github.com` always, and each `[github] hosts`
/// entry. A URL on any other host is [`GhUnknown::NotGitHub`] and no `gh` process is ever started
/// for it — the user's `gh` would send an inherited Enterprise token to whatever host it is
/// asked about (`ADR-0048`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GithubHosts(BTreeSet<GithubHost>);

impl Default for GithubHosts {
    /// `github.com` alone: no `[github] hosts` entry.
    fn default() -> Self {
        Self(BTreeSet::from([GithubHost::github_com()]))
    }
}

impl GithubHosts {
    /// `github.com` and every `configured` host.
    #[must_use]
    pub fn new(configured: &[GithubHost]) -> Self {
        let mut hosts = Self::default();
        hosts.0.extend(configured.iter().cloned());
        hosts
    }

    /// The GitHub host a URL's `host` names, compared without regard to ASCII case; `None` when
    /// it is not one.
    #[must_use]
    pub fn recognise(&self, host: &str) -> Option<GithubHost> {
        self.0
            .iter()
            .find(|known| known.as_str().eq_ignore_ascii_case(host))
            .cloned()
    }
}

/// The `NotGitHub` host for a push URL that is a path on this machine.
const LOCAL_PATH_HOST: &str = "a local path";

/// A GitHub repository as a push URL names it: its host, owner and name, never a credential.
/// The host is part of its identity: one owner/name on two hosts is two repositories.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct GithubRepo {
    /// The GitHub host the URL names.
    pub host: GithubHost,
    /// The owner (a user or an organisation), as the URL spells it.
    pub owner: String,
    /// The repository's name, `.git` stripped, as the URL spells it.
    pub name: String,
}

impl GithubRepo {
    /// Whether two URL spellings name one repository: one host, and owners and names equal
    /// without regard to ASCII case, as GitHub compares them.
    #[must_use]
    pub fn same_repository(&self, other: &Self) -> bool {
        self.host == other.host
            && self.owner.eq_ignore_ascii_case(&other.owner)
            && self.name.eq_ignore_ascii_case(&other.name)
    }
}

/// A repository's `nameWithOwner` exactly as GitHub returned it: its canonical spelling, which
/// survives a rename and a case difference in the URL a branch pushes to.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct RepoNameWithOwner(String);

impl RepoNameWithOwner {
    /// Wraps GitHub's spelling.
    #[must_use]
    pub fn new(name_with_owner: String) -> Self {
        Self(name_with_owner)
    }

    /// GitHub's spelling.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// R44: what git said about one local branch's push, parsed. Built only from the two guarded
/// calls, run inside the branch's worktree; nothing about configuration is computed here.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedPush {
    /// `%(push:remotename)`: the remote a push goes to.
    pub remote: RemoteName,
    /// R45: git's remote-side name of the branch (`%(push:remoteref)`, or `%(upstream:remoteref)`
    /// when the push goes to the upstream's own remote-tracking ref): the pull request's head.
    /// It may differ from the local branch's name.
    pub pushed_branch: BranchName,
    /// The one GitHub repository every push URL of the remote names, on a known GitHub host.
    pub repo: GithubRepo,
}

/// R44 call 1's stdout → (remote, pushed branch), or the fixed reason (R44's table, R45's rules).
///
/// `stdout` is `for-each-ref`'s output for the prefix pattern `refs/heads/<requested>`: one line
/// per matching ref, seven NUL-separated fields (`%(refname)`, `%(push)`, `%(push:remotename)`,
/// `%(push:remoteref)`, `%(upstream)`, `%(upstream:remotename)`, `%(upstream:remoteref)`). Only
/// the row whose `%(refname)` is exactly `refs/heads/<requested>` is read (R45, r9 F-2): a
/// descendant such as `<requested>/child` never answers for a deleted `<requested>`. In that row:
/// 1. an empty `%(push)`: git names no push destination;
/// 2. a `%(push:remoteref)`: that is the pushed branch (an explicit `remote.<r>.push` refspec);
/// 3. otherwise, `%(push)` and `%(push:remotename)` equal to the upstream's: the pushed branch is
///    `%(upstream:remoteref)`;
/// 4. otherwise git names no remote-side branch for this push.
///
/// A pushed ref outside `refs/heads/` reads as rule 4.
///
/// # Errors
///
/// [`GhUnknown::BranchGone`] when no row is the requested branch's,
/// [`GhUnknown::NoPushDestination`] by rule 1, [`GhUnknown::PushBranchUnnamed`] by rule 4, and
/// [`GhUnknown::PushUnresolved`] when the exact row is not seven fields of text, or git names a
/// pushed branch but not the remote it goes to.
pub fn parse_push_destination(
    requested: &BranchName,
    stdout: &[u8],
) -> Result<(RemoteName, BranchName), GhUnknown> {
    let wanted = format!("refs/heads/{}", requested.as_str());
    let Some(row) = stdout
        .split(|byte| *byte == b'\n')
        .find(|line| line.split(|byte| *byte == 0).next() == Some(wanted.as_bytes()))
    else {
        return Err(GhUnknown::BranchGone);
    };
    let text = std::str::from_utf8(row).map_err(|_| GhUnknown::PushUnresolved)?;
    let fields: Vec<&str> = text.split('\0').collect();
    let [
        _refname,
        push,
        push_remote,
        push_remoteref,
        upstream,
        upstream_remote,
        upstream_remoteref,
    ] = fields[..]
    else {
        return Err(GhUnknown::PushUnresolved);
    };
    if push.is_empty() {
        return Err(GhUnknown::NoPushDestination);
    }
    let pushed_ref = if !push_remoteref.is_empty() {
        push_remoteref
    } else if push == upstream && !push_remote.is_empty() && push_remote == upstream_remote {
        upstream_remoteref
    } else {
        return Err(GhUnknown::PushBranchUnnamed);
    };
    let pushed = pushed_ref
        .strip_prefix("refs/heads/")
        .filter(|name| !name.is_empty())
        .ok_or(GhUnknown::PushBranchUnnamed)?;
    if push_remote.is_empty() {
        return Err(GhUnknown::PushUnresolved);
    }
    Ok((
        RemoteName::new(push_remote.to_owned()),
        BranchName::new(pushed.to_owned()),
    ))
}

/// R44 call 2's stdout (`remote get-url --push --all`, one URL per line) → the push repository,
/// or the fixed reason. Two URLs that differ only in form or ASCII case name one GitHub
/// repository when they name one host of `hosts`; two foreign URLs name one repository when host
/// and path agree.
///
/// # Errors
///
/// [`GhUnknown::UnparsedUrl`] when a URL is in none of the three measured forms,
/// [`GhUnknown::AmbiguousPushUrls`] when the URLs name more than one repository (on a GitHub host
/// or anywhere else), [`GhUnknown::NotGitHub`] when they name one repository and it is on none of
/// `hosts` (its host, inert; never a credential), and [`GhUnknown::PushUnresolved`] when git
/// printed no URL or not text.
pub fn parse_push_urls(
    remote: &RemoteName,
    stdout: &[u8],
    hosts: &GithubHosts,
) -> Result<GithubRepo, GhUnknown> {
    let text = std::str::from_utf8(stdout).map_err(|_| GhUnknown::PushUnresolved)?;
    let mut destinations: Vec<RemoteUrl> = Vec::new();
    for url in text.lines().filter(|line| !line.is_empty()) {
        let destination = parse_remote_url(url, hosts);
        if destination == RemoteUrl::Unparsed {
            return Err(GhUnknown::UnparsedUrl {
                remote: remote.clone(),
            });
        }
        if !destinations
            .iter()
            .any(|seen| seen.same_destination(&destination))
        {
            destinations.push(destination);
        }
    }
    match destinations.as_slice() {
        [] => Err(GhUnknown::PushUnresolved),
        [RemoteUrl::GitHub(repo)] => Ok(repo.clone()),
        [RemoteUrl::Elsewhere { host, .. }] => Err(GhUnknown::NotGitHub {
            remote: remote.clone(),
            host: InertText::from_untrusted(host),
        }),
        [RemoteUrl::Unparsed] | [_, _, ..] => Err(GhUnknown::AmbiguousPushUrls {
            remote: remote.clone(),
        }),
    }
}

/// One push URL, read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RemoteUrl {
    /// One of the three measured forms on a GitHub host `h` of the known set:
    /// `git@h:o/r(.git)`, `ssh://[user@]h[:port]/o/r(.git)`, `https://[credentials@]h/o/r(.git)`.
    GitHub(GithubRepo),
    /// A URL on another host, or a path on this machine (`host` is "a local path").
    Elsewhere {
        /// The host without user, credentials or port, raw; minted inert where it becomes a
        /// reason.
        host: String,
        /// Where git would go, credential-free, compared exactly to tell two repositories
        /// apart and never shown: on another host `<transport>://<host>[:<port>]<path>` (host
        /// lowercased, `ssh` for every ssh spelling, an scp-like relative path under `/~/`);
        /// on this machine the path as git printed it (a `file://` URL as its absolute path).
        /// Only trailing `/` is dropped. Nothing else is equated: whether a foreign server
        /// serves `x` and `x.git` as one repository is not agentlemancer's to know (slice5-r3 F-2).
        location: String,
    },
    /// A URL on a GitHub host in none of the measured forms, or no URL shape agentlemancer knows.
    Unparsed,
}

impl RemoteUrl {
    /// Whether two readings name one repository: GitHub's by host, and owner and name without
    /// regard to ASCII case; any other by its exact location.
    #[must_use]
    pub fn same_destination(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::GitHub(left), Self::GitHub(right)) => left.same_repository(right),
            (
                Self::Elsewhere { location, .. },
                Self::Elsewhere {
                    location: other_location,
                    ..
                },
            ) => location == other_location,
            (Self::GitHub(_) | Self::Elsewhere { .. } | Self::Unparsed, _) => false,
        }
    }
}

/// `path` without trailing `/`, the root itself kept.
fn without_trailing_slash(path: &str) -> &str {
    let trimmed = path.trim_end_matches('/');
    if trimmed.is_empty() && !path.is_empty() {
        "/"
    } else {
        trimmed
    }
}

/// A reading of a repository on another `host`, reached by `transport` (a URL scheme, `ssh`
/// for each of git's ssh spellings) at `port`, under the absolute `path`.
fn elsewhere(transport: &str, host: &str, port: &str, path: &str) -> RemoteUrl {
    let transport = transport.to_ascii_lowercase();
    let transport = match transport.as_str() {
        "git+ssh" | "ssh+git" => "ssh",
        other => other,
    };
    RemoteUrl::Elsewhere {
        host: host.to_owned(),
        location: format!(
            "{transport}://{}{port}{}",
            host.to_ascii_lowercase(),
            without_trailing_slash(path)
        ),
    }
}

/// A path on this machine, as git names it: `push` and `push.git`, or `/srv/x` and `srv/x`, are
/// different directories, so nothing but trailing `/` (the same directory) is dropped
/// (slice5-r2 F-2).
fn local(path: &str) -> RemoteUrl {
    RemoteUrl::Elsewhere {
        host: LOCAL_PATH_HOST.to_owned(),
        location: without_trailing_slash(path).to_owned(),
    }
}

/// Reads one push URL: the three measured forms on a GitHub host of `hosts`, any other host, or
/// a local path. User names and credentials are dropped wherever they appear.
#[must_use]
pub fn parse_remote_url(url: &str, hosts: &GithubHosts) -> RemoteUrl {
    if let Some((scheme, rest)) = url.split_once("://") {
        let (authority, path) = rest.find('/').map_or((rest, ""), |at| rest.split_at(at));
        let (host, port) = host_and_port(
            authority
                .rsplit_once('@')
                .map_or(authority, |(_, host)| host),
        );
        if host.is_empty() {
            // `file:///abs/path`: the path after the empty authority, absolute.
            return if scheme.eq_ignore_ascii_case("file") {
                local(path)
            } else {
                RemoteUrl::Unparsed
            };
        }
        let Some(github) = hosts.recognise(host) else {
            return elsewhere(scheme, host, port, path);
        };
        if scheme == "https" || scheme == "ssh" {
            return owner_and_name(github, path.strip_prefix('/').unwrap_or(path))
                .map_or(RemoteUrl::Unparsed, RemoteUrl::GitHub);
        }
        return RemoteUrl::Unparsed;
    }
    // git's scp-like form: a `:` before any `/`, `[user@]host:path`. Anything else is a path.
    match url.split_once(':') {
        Some((before, path)) if !before.contains('/') && !before.is_empty() => {
            let host = before.rsplit_once('@').map_or(before, |(_, host)| host);
            if let Some(github) = hosts.recognise(host) {
                owner_and_name(github, path).map_or(RemoteUrl::Unparsed, RemoteUrl::GitHub)
            } else if host.is_empty() {
                RemoteUrl::Unparsed
            } else {
                // scp-like paths are relative to the login's home unless absolute.
                let path = if path.starts_with('/') {
                    path.to_owned()
                } else if path.starts_with('~') {
                    format!("/{path}")
                } else {
                    format!("/~/{path}")
                };
                elsewhere("ssh", host, "", &path)
            }
        }
        Some(_) | None => local(url),
    }
}

/// An authority's host and port (`:<port>`, or empty): a bracketed IPv6 literal whole,
/// otherwise everything before the first `:`.
fn host_and_port(authority: &str) -> (&str, &str) {
    let split = if authority.starts_with('[') {
        authority.find(']').map_or(authority.len(), |end| end + 1)
    } else {
        authority.find(':').unwrap_or(authority.len())
    };
    authority.split_at(split)
}

/// `owner/name` or `owner/name.git` on `host`, each part one or more of GitHub's name characters.
fn owner_and_name(host: GithubHost, path: &str) -> Option<GithubRepo> {
    let path = path.strip_suffix('/').unwrap_or(path);
    let path = path.strip_suffix(".git").unwrap_or(path);
    let (owner, name) = path.split_once('/')?;
    let valid = |part: &str| {
        !part.is_empty()
            && part != "."
            && part != ".."
            && part
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.'))
    };
    (valid(owner) && valid(name)).then(|| GithubRepo {
        host,
        owner: owner.to_owned(),
        name: name.to_owned(),
    })
}

/// A branch's pull-request answer, as the detail pane and the `i` overlay draw it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PrAnswer {
    /// `[github] pull_requests = false`: no `gh` process is ever started.
    Off,
    /// No lane has asked yet.
    NotAsked,
    /// The row has no branch to ask about, and why (R25: positive evidence only).
    NotApplicable(PrInapplicable),
    /// Asked, and no answer could be given.
    Unknown(GhUnknown),
    /// GitHub answered.
    Known {
        /// The answer.
        value: PrFacts,
        /// The monotonic instant the answer was learned (its age is drawn).
        learned: ElapsedMillis,
    },
}

/// Why a worktree row has no pull request to ask about, from positive evidence only.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PrInapplicable {
    /// The listing names the worktree with no branch (`Location::Detached`).
    Detached,
    /// A bare hub's own row.
    BareRepository,
    /// A plain-folder project's row.
    PlainFolder,
}

/// Whether a worktree row's branch can be asked about (R25).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PrApplicability {
    /// The row's local branch; its push destination is resolved before any call (R44).
    Ask(BranchName),
    /// The row positively has no branch to ask about.
    Inapplicable(PrInapplicable),
    /// The listing has not been asked about the row yet.
    NotAsked,
    /// The listing could not say which branch the row is on.
    Unknown(GhUnknown),
}

/// R25 (step0 F-2): applicability from positive evidence only, decided on the drawn row.
///
/// A plain folder only from [`ListingProvenance::PlainFolder`], bare only from
/// [`TreeKind::Bare`], detached only from a listed row with no branch
/// ([`Location::Detached`]). A disputed row, a row whose location is Unknown (a Card-proven row
/// of a project whose listing failed, a row a stale listing lacks) reads Unknown with that
/// reason, never "detached" and never "no PR".
#[must_use]
pub fn pr_applicability(chamber: &Chamber) -> PrApplicability {
    let sampled = match &chamber.listing {
        ListingProvenance::PlainFolder => {
            return PrApplicability::Inapplicable(PrInapplicable::PlainFolder);
        }
        ListingProvenance::Fresh { sampled } => Some(*sampled),
        ListingProvenance::Stale { last_sampled, .. } => Some(*last_sampled),
        ListingProvenance::Resolved => None,
    };
    match &chamber.tree {
        TreeKind::Bare => return PrApplicability::Inapplicable(PrInapplicable::BareRepository),
        TreeKind::Disputed(failure) => {
            return PrApplicability::Unknown(GhUnknown::BranchNotKnown(failure.clone()));
        }
        TreeKind::Working => {}
    }
    if let Some(branch) = &chamber.branch {
        return PrApplicability::Ask(branch.clone());
    }
    let no_branch = |at: ElapsedMillis| {
        PrApplicability::Unknown(GhUnknown::BranchNotKnown(GitFailure {
            expected: "the worktree's branch".to_owned(),
            found: "no branch with a branch fact".to_owned(),
            at,
        }))
    };
    match &chamber.location {
        GitAnswer::Known {
            value: Location::Detached,
            ..
        } => PrApplicability::Inapplicable(PrInapplicable::Detached),
        GitAnswer::Unknown(failure) => {
            PrApplicability::Unknown(GhUnknown::BranchNotKnown(failure.clone()))
        }
        GitAnswer::NotAsked => PrApplicability::NotAsked,
        // Not reachable with no branch (`reconcile::location`): said as what it is, never asked.
        GitAnswer::Known {
            value: Location::LocalOnly { .. } | Location::Pushed(_),
            learned,
        } => no_branch(*learned),
        GitAnswer::NotApplicable(_) => no_branch(sampled.unwrap_or(ElapsedMillis::new(0))),
    }
}

/// What GitHub says about a branch.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PrFacts {
    /// Every needed connection was complete and none matched.
    NoPullRequest,
    /// The newest matching pull request.
    PullRequest(PullRequest),
}

/// A pull request number on its repository.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct PrNumber(u64);

impl PrNumber {
    /// Wraps GitHub's number.
    #[must_use]
    pub const fn new(number: u64) -> Self {
        Self(number)
    }

    /// The number.
    #[must_use]
    pub const fn get(self) -> u64 {
        self.0
    }
}

/// A pull request's state.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PrState {
    /// Open.
    Open,
    /// Closed without merging.
    Closed,
    /// Merged, at GitHub's `mergedAt`.
    Merged {
        /// When it was merged.
        at: Timestamp,
    },
}

/// The pull request matched to a branch.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PullRequest {
    /// Its number.
    pub number: PrNumber,
    /// Its state.
    pub state: PrState,
    /// Whether it is a draft.
    pub draft: bool,
    /// Its URL, GitHub's bytes minted inert at the parse.
    pub url: InertText,
    /// The commit its checks ran on (its last commit), when GitHub named one.
    pub head_oid: Option<Oid>,
    /// The checks on that commit. A merged pull request keeps its last rollup.
    pub checks: Checks,
    /// Its review, with [`ReviewFields::state`]'s precedence already applied.
    pub review: ReviewState,
    /// How far it is towards merging while open; a merged or closed pull request is
    /// [`Self::state`]'s, which this never contradicts.
    pub merge: MergeProgress,
}

/// A pull request's review, with its precedence already applied
/// ([`ReviewFields::state`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReviewState {
    /// No review decides it yet (`REVIEW_REQUIRED`, or no review).
    NoneYet,
    /// The decision, or a read latest review, requests changes.
    ChangesRequested,
    /// A read review thread is unresolved, and no change is requested.
    ThreadsOpen,
    /// Approved, every reviewer and thread read, none unresolved.
    Approved,
    /// More reviewers or threads exist than were read (or GitHub returned `null` for one of
    /// them), and nothing read blocks it: never approved.
    NotFullyRead {
        /// `reviewThreads`' `totalCount`; `None` for a `null` connection.
        threads: Option<u32>,
        /// `latestReviews`' `totalCount`; `None` for a `null` connection.
        reviewers: Option<u32>,
    },
}

/// How far an **open** pull request is towards merging ([`MergeFields::progress`]); a merged or
/// closed pull request is [`PrState`]'s, so the two can never disagree.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MergeProgress {
    /// Not queued, no auto-merge.
    Open,
    /// In the merge queue, waiting or merging.
    Queued,
    /// In the merge queue, which cannot merge it (`UNMERGEABLE`).
    QueueFailed,
    /// Auto-merge is enabled.
    AutoMerge,
    /// Auto-merge is enabled and GitHub says the branch conflicts.
    Conflicting,
}

/// GitHub's `reviewDecision` on a pull request.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReviewDecision {
    /// `APPROVED`.
    Approved,
    /// `CHANGES_REQUESTED`.
    ChangesRequested,
    /// `REVIEW_REQUIRED`.
    ReviewRequired,
    /// A decision this build does not know: never read as an approval.
    Unrecognized,
}

impl ReviewDecision {
    /// Reads GitHub's spelling; any other is [`Self::Unrecognized`].
    #[must_use]
    pub fn parse(decision: &str) -> Self {
        match decision {
            "APPROVED" => Self::Approved,
            "CHANGES_REQUESTED" => Self::ChangesRequested,
            "REVIEW_REQUIRED" => Self::ReviewRequired,
            _ => Self::Unrecognized,
        }
    }
}

/// One reviewer's latest review (`latestReviews.nodes[].state`), as the precedence reads it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LatestReview {
    /// `APPROVED`.
    Approved,
    /// `CHANGES_REQUESTED`.
    ChangesRequested,
    /// `COMMENTED`, `DISMISSED`, `PENDING` or a state this build does not know: neither approves
    /// nor blocks.
    Other,
}

impl LatestReview {
    /// Reads GitHub's spelling; any other is [`Self::Other`].
    #[must_use]
    pub fn parse(state: &str) -> Self {
        match state {
            "APPROVED" => Self::Approved,
            "CHANGES_REQUESTED" => Self::ChangesRequested,
            _ => Self::Other,
        }
    }
}

/// One review thread (`reviewThreads.nodes[].isResolved`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReviewThread {
    /// `isResolved: true`.
    Resolved,
    /// `isResolved: false`.
    Unresolved,
}

impl ReviewThread {
    /// GitHub's `isResolved`.
    #[must_use]
    pub const fn from_resolved(resolved: bool) -> Self {
        if resolved {
            Self::Resolved
        } else {
            Self::Unresolved
        }
    }
}

/// A review connection as GitHub returned it: its `totalCount` and the nodes read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReadConnection<T> {
    /// GitHub's `totalCount`.
    pub total: u32,
    /// The nodes read.
    pub nodes: Vec<T>,
}

impl<T> ReadConnection<T> {
    /// Whether every node GitHub counted was read.
    #[must_use]
    pub fn complete(&self) -> bool {
        usize::try_from(self.total).is_ok_and(|total| total == self.nodes.len())
    }
}

/// A pull request's review fields as GitHub returned them (`ADR-0035`). A `None` is an
/// explicit `null`: for the decision "no review rule decides", for a connection **incomplete**.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReviewFields {
    /// `reviewDecision`.
    pub decision: Option<ReviewDecision>,
    /// `latestReviews(first: 100)`.
    pub latest_reviews: Option<ReadConnection<LatestReview>>,
    /// `reviewThreads(first: 100)`.
    pub threads: Option<ReadConnection<ReviewThread>>,
}

impl ReviewFields {
    /// The precedence, the first that holds: (1) the decision or any read latest review
    /// requests changes; (2) any read thread is unresolved; (3) either connection is incomplete,
    /// or the decision is a spelling this agentlemancer does not know — never approved, whatever the
    /// decision says, and never "none yet" for a decision it could not read; (4) the decision
    /// approves, or (no decision) any read latest review does; (5) none yet.
    #[must_use]
    pub fn state(&self) -> ReviewState {
        let mut read_reviews = self
            .latest_reviews
            .iter()
            .flat_map(|connection| connection.nodes.iter());
        let changes_requested = self.decision == Some(ReviewDecision::ChangesRequested)
            || read_reviews
                .clone()
                .any(|review| *review == LatestReview::ChangesRequested);
        if changes_requested {
            return ReviewState::ChangesRequested;
        }
        let open_thread = self
            .threads
            .iter()
            .flat_map(|connection| connection.nodes.iter())
            .any(|thread| *thread == ReviewThread::Unresolved);
        if open_thread {
            return ReviewState::ThreadsOpen;
        }
        let complete = self.decision != Some(ReviewDecision::Unrecognized)
            && self.threads.as_ref().is_some_and(ReadConnection::complete)
            && self
                .latest_reviews
                .as_ref()
                .is_some_and(ReadConnection::complete);
        if !complete {
            return ReviewState::NotFullyRead {
                threads: self.threads.as_ref().map(|connection| connection.total),
                reviewers: self
                    .latest_reviews
                    .as_ref()
                    .map(|connection| connection.total),
            };
        }
        let approved = match self.decision {
            Some(ReviewDecision::Approved) => true,
            None => read_reviews.any(|review| *review == LatestReview::Approved),
            Some(
                ReviewDecision::ChangesRequested
                | ReviewDecision::ReviewRequired
                | ReviewDecision::Unrecognized,
            ) => false,
        };
        if approved {
            ReviewState::Approved
        } else {
            ReviewState::NoneYet
        }
    }
}

/// A merge-queue entry's `state`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum QueueEntryState {
    /// `QUEUED`.
    Queued,
    /// `AWAITING_CHECKS`.
    AwaitingChecks,
    /// `MERGEABLE`.
    Mergeable,
    /// `LOCKED`.
    Locked,
    /// `UNMERGEABLE`.
    Unmergeable,
    /// A state this build does not know.
    Unrecognized,
}

impl QueueEntryState {
    /// Reads GitHub's spelling; any other is [`Self::Unrecognized`].
    #[must_use]
    pub fn parse(state: &str) -> Self {
        match state {
            "QUEUED" => Self::Queued,
            "AWAITING_CHECKS" => Self::AwaitingChecks,
            "MERGEABLE" => Self::Mergeable,
            "LOCKED" => Self::Locked,
            "UNMERGEABLE" => Self::Unmergeable,
            _ => Self::Unrecognized,
        }
    }
}

/// GitHub's `mergeable` on a pull request.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mergeable {
    /// `MERGEABLE`.
    Mergeable,
    /// `CONFLICTING`.
    Conflicting,
    /// `UNKNOWN` (GitHub has not computed it yet), `null`, or a value this build does not know:
    /// no conflict known yet.
    Unknown,
}

impl Mergeable {
    /// Reads GitHub's spelling; any other is [`Self::Unknown`].
    #[must_use]
    pub fn parse(mergeable: &str) -> Self {
        match mergeable {
            "MERGEABLE" => Self::Mergeable,
            "CONFLICTING" => Self::Conflicting,
            _ => Self::Unknown,
        }
    }
}

/// A pull request's merge fields as GitHub returned them (`ADR-0035`), each `null` already
/// read as its nothing value.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MergeFields {
    /// `isInMergeQueue`.
    pub in_merge_queue: bool,
    /// `mergeQueueEntry.state`; `None` for `mergeQueueEntry: null`.
    pub queue_entry: Option<QueueEntryState>,
    /// `autoMergeRequest` is not `null`.
    pub auto_merge: bool,
    /// `mergeable`.
    pub mergeable: Mergeable,
}

impl MergeFields {
    /// The merge state for an open pull request: in the merge queue (`isInMergeQueue`), an
    /// `UNMERGEABLE` entry failed and any other entry — a waiting one, one whose state GitHub did
    /// not name, or a spelling this agentlemancer does not know — is queued, because GitHub said the
    /// pull request is in the queue; out of it, auto-merge, conflicting when GitHub says
    /// `CONFLICTING`; else open.
    #[must_use]
    pub const fn progress(&self) -> MergeProgress {
        if self.in_merge_queue {
            return match self.queue_entry {
                Some(QueueEntryState::Unmergeable) => MergeProgress::QueueFailed,
                Some(
                    QueueEntryState::Queued
                    | QueueEntryState::AwaitingChecks
                    | QueueEntryState::Mergeable
                    | QueueEntryState::Locked
                    | QueueEntryState::Unrecognized,
                )
                | None => MergeProgress::Queued,
            };
        }
        match (self.auto_merge, self.mergeable) {
            (true, Mergeable::Conflicting) => MergeProgress::Conflicting,
            (true, Mergeable::Mergeable | Mergeable::Unknown) => MergeProgress::AutoMerge,
            (false, Mergeable::Mergeable | Mergeable::Conflicting | Mergeable::Unknown) => {
                MergeProgress::Open
            }
        }
    }
}

/// The checks on a pull request's last commit.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Checks {
    /// `statusCheckRollup: null` on the last commit GitHub returned: no checks, never "zero
    /// checks". Only ever from a read `null`.
    None,
    /// GitHub returned no last commit for the pull request (`commits.nodes` empty), so neither
    /// its commit nor its rollup was read: Unknown, never "no checks" (final review F-1).
    NotRead,
    /// GitHub's rollup.
    Rollup {
        /// GitHub's own aggregate state.
        state: RollupState,
        /// The per-state counts, grouped.
        counts: CheckCounts,
    },
}

/// GitHub's `StatusState` for a rollup.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RollupState {
    /// `SUCCESS`.
    Success,
    /// `FAILURE`.
    Failure,
    /// `PENDING`.
    Pending,
    /// `ERROR`.
    Error,
    /// `EXPECTED`.
    Expected,
    /// A state this build does not know.
    Unrecognized,
}

impl RollupState {
    /// Reads GitHub's spelling; any other is [`Self::Unrecognized`].
    #[must_use]
    pub fn parse(state: &str) -> Self {
        match state {
            "SUCCESS" => Self::Success,
            "FAILURE" => Self::Failure,
            "PENDING" => Self::Pending,
            "ERROR" => Self::Error,
            "EXPECTED" => Self::Expected,
            _ => Self::Unrecognized,
        }
    }
}

/// Check runs and status contexts grouped by what their state means.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct CheckCounts {
    /// `SUCCESS`.
    pub passed: u32,
    /// `FAILURE`, `CANCELLED`, `TIMED_OUT`, `STARTUP_FAILURE`, `ACTION_REQUIRED`, `ERROR`.
    pub failed: u32,
    /// `IN_PROGRESS`, `QUEUED`, `PENDING`, `WAITING`, `REQUESTED`, `EXPECTED`.
    pub pending: u32,
    /// `NEUTRAL`, `SKIPPED`, `STALE`.
    pub skipped: u32,
    /// `COMPLETED` and any state this build does not know.
    pub unrecognized: u32,
    /// GitHub's own `totalCount`, never a sum agentlemancer made.
    pub total: u32,
}

/// Groups GitHub's per-state counts (`checkRunCountsByState` and `statusContextCountsByState`,
/// together) into [`CheckCounts`]; `total` is GitHub's own `totalCount`, kept as given.
#[must_use]
pub fn group_checks(total: u32, buckets: &[(String, u32)]) -> CheckCounts {
    let mut counts = CheckCounts {
        total,
        ..CheckCounts::default()
    };
    for (state, count) in buckets {
        let slot = match state.as_str() {
            "SUCCESS" => &mut counts.passed,
            "FAILURE" | "CANCELLED" | "TIMED_OUT" | "STARTUP_FAILURE" | "ACTION_REQUIRED"
            | "ERROR" => &mut counts.failed,
            "IN_PROGRESS" | "QUEUED" | "PENDING" | "WAITING" | "REQUESTED" | "EXPECTED" => {
                &mut counts.pending
            }
            "NEUTRAL" | "SKIPPED" | "STALE" => &mut counts.skipped,
            _ => &mut counts.unrecognized,
        };
        *slot = slot.saturating_add(*count);
    }
    counts
}

/// Why a branch's pull-request answer is Unknown: a closed set of fixed reasons. Neither git's
/// nor `gh`'s stderr is ever kept.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GhUnknown {
    /// Starting `gh` failed with "not found".
    NotInstalled,
    /// `gh` exited 4: not authenticated.
    NotLoggedIn,
    /// GitHub refused `gh`'s token (HTTP 401, bad credentials).
    TokenRefused,
    /// GitHub could not be reached (dial, proxy, DNS, TLS, deadline).
    Unreachable,
    /// `gh` was killed at agentlemancer's timeout.
    TimedOut {
        /// The timeout it was given.
        after_millis: u64,
    },
    /// GitHub's rate limit is spent or nearly so.
    RateLimited {
        /// When GitHub said it resets, when it said.
        resume_at: Option<Timestamp>,
    },
    /// GitHub has no such repository (`NOT_FOUND`).
    RepositoryNotFound,
    /// GitHub answered with an error for this branch's connection, or left it out.
    AliasError,
    /// A connection held more candidates than were read, and what was read proves nothing
    /// (step0 F-3).
    IncompleteCandidates {
        /// The first such connection.
        connection: ConnectionSource,
        /// GitHub's `totalCount`.
        total: u32,
        /// How many candidates were read.
        read: u32,
    },
    /// `gh`'s answer was not in the expected shape.
    NotUnderstood,
    /// `gh` failed in a way the classification does not name.
    Failed {
        /// Its exit code (`None`: a signal, or it could not be started for another reason).
        exit: Option<i32>,
    },
    /// R44: git names no push destination for this branch.
    NoPushDestination,
    /// R45: git names a push destination but not the branch it pushes to.
    PushBranchUnnamed,
    /// R45: no ref is exactly `refs/heads/<branch>`.
    BranchGone,
    /// The push remote's URLs are on no GitHub host agentlemancer knows: not github.com and not
    /// a `[github] hosts` entry.
    NotGitHub {
        /// The remote.
        remote: RemoteName,
        /// The first URL's host (never a user or a credential), inert.
        host: InertText,
    },
    /// A push URL in none of the measured forms.
    UnparsedUrl {
        /// The remote.
        remote: RemoteName,
    },
    /// The push URLs name more than one repository.
    AmbiguousPushUrls {
        /// The remote.
        remote: RemoteName,
    },
    /// R44: either git call failed (a non-zero exit, a timeout, git not runnable, a gone
    /// worktree folder); its stderr is not kept.
    PushUnresolved,
    /// The listing could not say which branch the row is on (F-2), with the listing's reason.
    BranchNotKnown(GitFailure),
    /// R34: the lane thread is gone.
    LaneStopped,
}

impl GhUnknown {
    /// agentlemancer's fixed words for this reason, as the detail pane, the info overlay and
    /// `gentle doctor` draw it after `Unknown — `. Never gh's or git's stderr; the only foreign parts
    /// (a remote's name, a non-GitHub host, the listing's own reason) are minted inert here.
    #[must_use]
    pub fn words(&self) -> String {
        match self {
            Self::NotInstalled => "gh is not installed (no gh on PATH)".to_owned(),
            Self::NotLoggedIn => "gh is not logged in".to_owned(),
            Self::TokenRefused => "GitHub refused gh's token".to_owned(),
            Self::Unreachable => "GitHub could not be reached".to_owned(),
            Self::TimedOut { after_millis } => {
                format!(
                    "gh did not answer within {} s",
                    after_millis.div_ceil(1_000)
                )
            }
            Self::RateLimited {
                resume_at: Some(at),
            } => format!(
                "GitHub's rate limit is nearly spent; asking again after {}",
                at.utc_minute()
            ),
            Self::RateLimited { resume_at: None } => {
                "GitHub's rate limit is spent, and GitHub named no reset".to_owned()
            }
            Self::RepositoryNotFound => "GitHub has no such repository that gh can see".to_owned(),
            Self::AliasError => "GitHub answered this branch with an error".to_owned(),
            Self::IncompleteCandidates {
                connection,
                total,
                read,
            } => {
                let which = match connection {
                    ConnectionSource::Push => "the push repository",
                    ConnectionSource::Parent => "its parent",
                };
                format!(
                    "{which} has {total} pull requests under this name and {read} were read, \
                     which proves no match"
                )
            }
            Self::NotUnderstood => "gh's answer was not understood".to_owned(),
            Self::Failed { exit: Some(code) } => format!("gh failed (exit {code})"),
            Self::Failed { exit: None } => "gh failed (no exit code)".to_owned(),
            Self::NoPushDestination => "git names no push destination for this branch".to_owned(),
            Self::PushBranchUnnamed => "git does not name the branch this pushes to".to_owned(),
            Self::BranchGone => "the branch is gone".to_owned(),
            Self::NotGitHub { remote, host } => format!(
                "push remote `{}` is on {} (not github.com or a `[github] hosts` entry)",
                InertText::from_untrusted(remote.as_str()).as_str(),
                host.as_str()
            ),
            Self::UnparsedUrl { .. } => "push URL not understood".to_owned(),
            Self::AmbiguousPushUrls { .. } => "push URLs name several repositories".to_owned(),
            Self::PushUnresolved => "git could not name the push destination".to_owned(),
            Self::BranchNotKnown(failure) => format!(
                "the branch is not known: {}",
                InertText::from_untrusted(&failure.found).as_str()
            ),
            Self::LaneStopped => "the GitHub lane stopped".to_owned(),
        }
    }
}

/// Which `pullRequests` connection a candidate came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConnectionSource {
    /// The push repository's own.
    Push,
    /// Its parent's (the repository is a fork).
    Parent,
}

/// One `pullRequests` connection as GitHub returned it (step0 F-3): never flattened.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Connection {
    /// Which repository's connection this is.
    pub source: ConnectionSource,
    /// GitHub's `totalCount`.
    pub total: u32,
    /// The candidates read, newest first, as asked.
    pub nodes: Vec<PrCandidate>,
    /// An `errors[].path` names it, or GitHub left it out.
    pub error: bool,
}

impl Connection {
    /// The connection GitHub answered with an error for, or left out.
    #[must_use]
    pub const fn errored(source: ConnectionSource) -> Self {
        Self {
            source,
            total: 0,
            nodes: Vec::new(),
            error: true,
        }
    }
}

/// One candidate pull request, as GitHub returned it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PrCandidate {
    /// Its number.
    pub number: PrNumber,
    /// Its state.
    pub state: PrState,
    /// Whether it is a draft.
    pub draft: bool,
    /// Its URL, inert.
    pub url: InertText,
    /// GitHub's `createdAt`.
    pub created_at: Timestamp,
    /// GitHub's `headRefName`.
    pub head_ref: BranchName,
    /// The head repository's `nameWithOwner`; `None` when GitHub says `headRepository: null`
    /// (deleted), which never matches.
    pub head_repository: Option<RepoNameWithOwner>,
    /// The last commit's oid, when GitHub named one.
    pub head_oid: Option<Oid>,
    /// The checks on that commit.
    pub checks: Checks,
    /// Its review ([`ReviewFields::state`]), or the reason its review fields could not be read
    /// (absent or malformed): the branch's answer when this candidate is the match.
    pub review: Result<ReviewState, GhUnknown>,
    /// Its merge progress ([`MergeFields::progress`]), or the reason its merge fields could not
    /// be read: the branch's answer when this candidate is the match.
    pub merge: Result<MergeProgress, GhUnknown>,
}

/// R13, step0 F-3: the branch's pull request over the connections it needs.
///
/// A candidate matches when its `headRefName` is `pushed` (R44's remote-side name, not the local
/// one) and its head repository's `nameWithOwner` equals `push`, GitHub's canonical spelling of
/// the push repository. `parent` is `None` when the push repository has no parent.
///
/// # Errors
///
/// [`GhUnknown::AliasError`] when a needed connection carries an error;
/// [`GhUnknown::IncompleteCandidates`] (the first such connection) when a truncated connection
/// (`total` > nodes read) could hold a newer match than the newest one read, or when nothing
/// matched and a needed connection is truncated. Never "no PR", never an older PR. The match's
/// own review or merge reason when its fields could not be read: never a guessed
/// review or merge state.
pub fn match_pull_request(
    push: &RepoNameWithOwner,
    pushed: &BranchName,
    own: &Connection,
    parent: Option<&Connection>,
) -> Result<PrFacts, GhUnknown> {
    let needed: Vec<&Connection> = std::iter::once(own).chain(parent).collect();
    if needed.iter().any(|connection| connection.error) {
        return Err(GhUnknown::AliasError);
    }
    let newest = needed
        .iter()
        .flat_map(|connection| connection.nodes.iter())
        .filter(|candidate| {
            &candidate.head_ref == pushed && candidate.head_repository.as_ref() == Some(push)
        })
        .fold(None::<&PrCandidate>, |best, candidate| match best {
            Some(best) if best.created_at >= candidate.created_at => Some(best),
            Some(_) | None => Some(candidate),
        });
    for connection in &needed {
        let read = u32::try_from(connection.nodes.len()).unwrap_or(u32::MAX);
        if connection.total <= read {
            continue;
        }
        let oldest_read = connection
            .nodes
            .iter()
            .map(|candidate| candidate.created_at)
            .min();
        let proves_nothing_newer = match (newest, oldest_read) {
            (Some(found), Some(oldest)) => oldest < found.created_at,
            (Some(_) | None, None) | (None, Some(_)) => false,
        };
        if !proves_nothing_newer {
            return Err(GhUnknown::IncompleteCandidates {
                connection: connection.source,
                total: connection.total,
                read,
            });
        }
    }
    let Some(found) = newest else {
        return Ok(PrFacts::NoPullRequest);
    };
    Ok(PrFacts::PullRequest(PullRequest {
        number: found.number,
        state: found.state,
        draft: found.draft,
        url: found.url.clone(),
        head_oid: found.head_oid.clone(),
        checks: found.checks,
        review: found.review.clone()?,
        merge: found.merge.clone()?,
    }))
}

/// `rateLimit` as GitHub returned it with an answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RateLimit {
    /// What the call cost, in points.
    pub cost: u32,
    /// Points left in the window.
    pub remaining: u32,
    /// The window's points.
    pub limit: u32,
    /// When the window resets.
    pub reset_at: Timestamp,
}

/// One asked branch's connections in a repository's answer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BranchConnections {
    /// The pushed branch name it was asked under (R44).
    pub pushed: BranchName,
    /// The push repository's connection.
    pub own: Connection,
    /// The parent's, when the push repository is a fork.
    pub parent: Option<Connection>,
}

/// What GitHub answered for one repository: one entry per asked branch, in the asked order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RepoAnswer {
    /// The push repository's canonical `nameWithOwner`.
    pub repository: RepoNameWithOwner,
    /// Each asked branch's connections.
    pub branches: Vec<BranchConnections>,
    /// The call's rate-limit reading, when GitHub gave one.
    pub rate: Option<RateLimit>,
}

impl RepoAnswer {
    /// Each asked branch's answer, matched with [`match_pull_request`], in the asked order.
    #[must_use]
    pub fn facts(&self) -> Vec<(BranchName, Result<PrFacts, GhUnknown>)> {
        self.branches
            .iter()
            .map(|branch| {
                (
                    branch.pushed.clone(),
                    match_pull_request(
                        &self.repository,
                        &branch.pushed,
                        &branch.own,
                        branch.parent.as_ref(),
                    ),
                )
            })
            .collect()
    }
}

/// What one `gh` call produced: an answer (possibly partial, per connection), or one reason that
/// holds for every branch it asked about.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GhCall {
    /// GitHub answered.
    Answered(RepoAnswer),
    /// The call failed as a whole.
    Unknown(GhUnknown),
}

/// R46: per Chamber, a value from one shell-wide counter, renewed on every accepted tick whose
/// listing shows the Chamber on a different branch than the previous accepted tick did. A newer
/// epoch is a greater value.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct BranchEpoch(u64);

impl BranchEpoch {
    /// Wraps a counter value.
    #[must_use]
    pub const fn new(value: u64) -> Self {
        Self(value)
    }

    /// The counter value.
    #[must_use]
    pub const fn get(self) -> u64 {
        self.0
    }
}

/// (project, worktree, local branch): the identity of one answer (R44).
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct AnswerKey {
    /// The project.
    pub crypt: CryptId,
    /// The worktree, whose folder git is asked in.
    pub chamber: ChamberId,
    /// The local branch.
    pub branch: BranchName,
}

/// One part of a [`TipFingerprint`]: seen in the accepted tick, or not observed there.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Observed<T> {
    /// The tick observed it.
    Seen(T),
    /// The tick could not observe it (`NotAsked`, `Unknown`, `NotApplicable`): no evidence of a
    /// change.
    Unobserved,
}

/// What, in the accepted tick, would change a branch's answer (R23, step0 F-4).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TipFingerprint {
    /// The worktree's listed `HEAD`.
    pub local: Observed<Oid>,
    /// The remote-tracking tips of `Location::Pushed`'s remotes.
    pub remote_tracking: Observed<Vec<(RemoteName, Oid)>>,
}

/// One asked worktree branch: its worktree's path is where git is asked for its push
/// destination (R44).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BranchAsk {
    /// The worktree.
    pub chamber: ChamberId,
    /// Its local branch.
    pub branch: BranchName,
    /// The tips it is asked under.
    pub tips: TipFingerprint,
    /// Its Chamber's epoch when asked (R46).
    pub epoch: BranchEpoch,
}

/// One project's asked branches, the drawn `PR:` line's branch first.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RepoAsk {
    /// The project.
    pub crypt: CryptId,
    /// Its asked branches.
    pub branches: Vec<BranchAsk>,
}

/// What the shell asks the lane for, in priority order.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct GhAsk {
    /// The asked projects, one each (Arc 17 R9): the drawn `PR:` line's project first, then
    /// every other project with a visible worktree row, in list order.
    pub repos: Vec<RepoAsk>,
}

/// One `gh` call: one resolved GitHub push repository and the due branches git resolved to it,
/// each with its pushed branch name and the fingerprint and epoch it is asked under. Each result
/// is stored under exactly the key it names here.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RepoCall {
    /// The push repository.
    pub repo: GithubRepo,
    /// (key, pushed branch, fingerprint, epoch) per branch.
    pub branches: Vec<(AnswerKey, BranchName, TipFingerprint, BranchEpoch)>,
}

impl TipFingerprint {
    /// The tips the accepted tick shows for `chamber` (R23): its listed `HEAD`, and the
    /// remote-tracking tips of the remotes holding its branch — none for a local-only branch, so
    /// a first push changes the fingerprint. A part the tick could not observe is
    /// [`Observed::Unobserved`]: no evidence of a change.
    #[must_use]
    pub fn of(chamber: &Chamber) -> Self {
        let local = match &chamber.head {
            GitAnswer::Known {
                value: Some(oid), ..
            } => Observed::Seen(oid.clone()),
            GitAnswer::Known { value: None, .. }
            | GitAnswer::NotAsked
            | GitAnswer::Unknown(_)
            | GitAnswer::NotApplicable(_) => Observed::Unobserved,
        };
        let remote_tracking = match &chamber.location {
            GitAnswer::Known {
                value: Location::Pushed(remotes),
                ..
            } => Observed::Seen(
                remotes
                    .iter()
                    .map(|pushed| (pushed.remote.clone(), pushed.tip.clone()))
                    .collect(),
            ),
            GitAnswer::Known {
                value: Location::LocalOnly { .. },
                ..
            } => Observed::Seen(Vec::new()),
            GitAnswer::Known {
                value: Location::Detached,
                ..
            }
            | GitAnswer::NotAsked
            | GitAnswer::Unknown(_)
            | GitAnswer::NotApplicable(_) => Observed::Unobserved,
        };
        Self {
            local,
            remote_tracking,
        }
    }

    /// Whether `now` is evidence that the answer asked under `self` is out of date: a part
    /// [`Observed::Seen`] both then and now, and different. An unobserved part neither
    /// invalidates nor refreshes.
    #[must_use]
    pub fn changed_to(&self, now: &Self) -> bool {
        fn differs<T: PartialEq>(then: &Observed<T>, now: &Observed<T>) -> bool {
            match (then, now) {
                (Observed::Seen(then), Observed::Seen(now)) => then != now,
                (Observed::Seen(_) | Observed::Unobserved, Observed::Unobserved)
                | (Observed::Unobserved, Observed::Seen(_)) => false,
            }
        }
        differs(&self.local, &now.local) || differs(&self.remote_tracking, &now.remote_tracking)
    }
}

/// One host's latest `rateLimit` reading, with the instant it arrived (the `i` overlay's
/// `GitHub:` lines). Each GitHub host keeps its own window.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RateReading {
    /// The host whose window this is.
    pub host: GithubHost,
    /// When the call that returned it ended, on the shell's monotonic clock.
    pub at: ElapsedMillis,
    /// What the call cost, in points.
    pub cost: u32,
    /// Points left in the window.
    pub remaining: u32,
    /// The window's points.
    pub limit: u32,
    /// When the window resets.
    pub reset_at: Timestamp,
}

/// What one lane step produced, as it reaches the shell (`Wake::Github`): one answer per key it
/// was asked under, each with the epoch it was asked under (R46), and the call's rate reading
/// when it was a `gh` call that returned one.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct GhRound {
    /// (key, epoch asked under, answer).
    pub answers: Vec<(AnswerKey, BranchEpoch, PrAnswer)>,
    /// The call's rate-limit reading.
    pub rate: Option<RateReading>,
}

impl GhRound {
    /// The round one `gh` call produced for `call`: each named branch's answer under exactly the
    /// key, pushed branch and epoch the call named, learned at `now`. A whole-call failure is
    /// every branch's answer (R16); an answer GitHub did not give for a branch is
    /// [`GhUnknown::NotUnderstood`]. An answer whose rate reading has fewer than
    /// [`GH_RATE_FLOOR`] points left is, for every branch, `Unknown` — GitHub's rate limit is
    /// nearly spent, asking again after its reset (`ADR-0034`'s table) — and its reading is kept
    /// for the throttle and the cost line.
    #[must_use]
    pub fn of_call(call: &RepoCall, outcome: &GhCall, now: ElapsedMillis) -> Self {
        match outcome {
            GhCall::Unknown(reason) => Self {
                answers: call
                    .branches
                    .iter()
                    .map(|(key, _, _, epoch)| {
                        (key.clone(), *epoch, PrAnswer::Unknown(reason.clone()))
                    })
                    .collect(),
                rate: None,
            },
            GhCall::Answered(answer) => {
                let rate = answer.rate.map(|rate| RateReading {
                    host: call.repo.host.clone(),
                    at: now,
                    cost: rate.cost,
                    remaining: rate.remaining,
                    limit: rate.limit,
                    reset_at: rate.reset_at,
                });
                let below_floor = rate
                    .as_ref()
                    .filter(|rate| rate.remaining < GH_RATE_FLOOR)
                    .map(|rate| rate.reset_at);
                let facts = answer.facts();
                let answers = call
                    .branches
                    .iter()
                    .enumerate()
                    .map(|(index, (key, pushed, _, epoch))| {
                        let answer = match (below_floor, facts.get(index)) {
                            (Some(reset_at), _) => PrAnswer::Unknown(GhUnknown::RateLimited {
                                resume_at: Some(reset_at),
                            }),
                            (None, Some((named, Ok(value)))) if named == pushed => {
                                PrAnswer::Known {
                                    value: value.clone(),
                                    learned: now,
                                }
                            }
                            (None, Some((named, Err(reason)))) if named == pushed => {
                                PrAnswer::Unknown(reason.clone())
                            }
                            (None, Some(_) | None) => PrAnswer::Unknown(GhUnknown::NotUnderstood),
                        };
                        (key.clone(), *epoch, answer)
                    })
                    .collect();
                Self { answers, rate }
            }
        }
    }
}

/// What the lane does next ([`GhSchedule::next_call`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GhStep {
    /// Ask git, inside each key's worktree, where its branch pushes (R44) — in this order, the
    /// drawn `PR:` line's branch first — reporting each with [`GhSchedule::on_resolved`], then
    /// [`GhSchedule::resolutions_ended`].
    Resolve(Vec<AnswerKey>),
    /// Ask `gh` about these branches of one repository, then [`GhSchedule::answered`].
    Call(RepoCall),
    /// Nothing is due before this instant; wait for it or for a new ask.
    WaitUntil(ElapsedMillis),
    /// Nothing is asked: wait for a new ask.
    Idle,
}

/// An answer the lane holds: the tips and epoch it was asked under, and when it was learned.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Cached {
    tips: TipFingerprint,
    epoch: BranchEpoch,
    at: ElapsedMillis,
}

/// The step the lane has started and not finished.
#[derive(Debug, Clone, PartialEq, Eq)]
enum InFlight {
    /// Resolutions of these keys, each asked under its tips and epoch, not yet reported.
    Resolving(BTreeMap<AnswerKey, (TipFingerprint, BranchEpoch)>),
    /// A `gh` call.
    Calling,
}

/// The `gh` lane's pure schedule (R15, R23, R44, R46): given the latest ask, what it
/// has answered and the time, which branch's push destination to resolve next, or which
/// repository to call. Time is data: every instant is handed in.
///
/// - A branch is **due** when it was never answered, when its 60 s TTL ([`GH_TTL_MILLIS`]) ended,
///   when a part of its [`TipFingerprint`] seen both then and now differs, or when the ask carries
///   a newer [`BranchEpoch`] for its worktree than its answer was asked under.
/// - Every due branch is **resolved immediately before the call it serves** ([`GhStep::Resolve`],
///   R44): only once a call could start now — the gap since the last call passed — the whole
///   ask's due branches in one step, the drawn `PR:` line's first, with no gap between them (two
///   local git calls each); a failed resolution is its answer, and no call names it. Due branches
///   resolved to one repository — one host, owner and name — go into **one** [`RepoCall`], built
///   from the held ask's tips and epoch when the call is built. A resolution is never kept across
///   a wait: whenever the schedule waits, every resolution not yet called is dropped and resolved
///   again before its call.
/// - **A refresh carries its repository's half-stale branches** (Arc 17 R14): whenever a branch
///   is due, every other asked branch of the same project whose answer is at least half the TTL
///   old (`age >= GH_TTL_MILLIS / 2`) is resolved and called with it — after the due branches,
///   within the [`GH_BRANCHES_PER_CALL`] chunk, and only when git resolves it to the call's
///   repository — so one repository's branches converge onto one refresh instead of each
///   expiring on its own minute. Nothing is ever called for half-stale branches alone.
/// - **One step in flight**, and every `gh` call starts at least [`GH_CALL_GAP_MILLIS`] after the
///   previous call started, whatever host either asked; there is no other cadence and no retry
///   rule.
/// - **The rate suspension is per host** (`ADR-0034`, `ADR-0048`): after an answer from a host
///   with fewer than [`GH_RATE_FLOOR`] points left, or a call that host refused as rate-limited
///   naming its reset, no call to that host starts before that reset; the other hosts' calls go
///   on. Which host a branch's call goes to is only known once git has resolved it, so the
///   schedule remembers the host each branch **last resolved to** — never the resolution itself —
///   and holds a branch whose last host is suspended: it is neither resolved nor called until
///   that reset, then resolved afresh, so a remote re-pointed meanwhile is followed then. A
///   branch first resolved to a suspended host is resolved once, its resolution dropped and the
///   branch held from then on; nothing is called for it. A rate-limit refusal that names no reset
///   sets no deadline agentlemancer would have to invent; its branches are asked again at their
///   TTL.
#[derive(Debug, Clone, Default)]
pub struct GhSchedule {
    ask: GhAsk,
    cache: BTreeMap<AnswerKey, Cached>,
    resolved: BTreeMap<AnswerKey, (ResolvedPush, BranchEpoch)>,
    in_flight: Option<InFlight>,
    last_call: Option<ElapsedMillis>,
    /// The host each asked branch last resolved to: what holds it while that host is suspended.
    last_hosts: BTreeMap<AnswerKey, GithubHost>,
    /// Each suspended host's reset, on the wall clock.
    suspended: BTreeMap<GithubHost, Timestamp>,
}

impl GhSchedule {
    /// A schedule with nothing asked and nothing answered.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Replaces the held ask with `ask` (the latest wins). A key whose epoch in `ask` is newer
    /// than its cached answer's is due at once (R46); a resolution waiting for its call under an
    /// older epoch is dropped.
    pub fn on_ask(&mut self, ask: GhAsk) {
        self.ask = ask;
    }

    /// The asked keys in priority order, with the tips and epoch each is asked under.
    fn asked(&self) -> Vec<(AnswerKey, TipFingerprint, BranchEpoch)> {
        self.ask
            .repos
            .iter()
            .flat_map(|repo| {
                repo.branches.iter().map(|branch| {
                    (
                        AnswerKey {
                            crypt: repo.crypt.clone(),
                            chamber: branch.chamber.clone(),
                            branch: branch.branch.clone(),
                        },
                        branch.tips.clone(),
                        branch.epoch,
                    )
                })
            })
            .collect()
    }

    /// Whether `key`, asked under `tips` and `epoch`, needs a new answer at `now`.
    fn due(
        &self,
        key: &AnswerKey,
        tips: &TipFingerprint,
        epoch: BranchEpoch,
        now: ElapsedMillis,
    ) -> bool {
        self.cache.get(key).is_none_or(|cached| {
            cached.epoch < epoch
                || cached.tips.changed_to(tips)
                || now.as_u64() >= cached.at.as_u64().saturating_add(GH_TTL_MILLIS)
        })
    }

    /// Whether `key`'s answer is at least half the TTL old at `now` (R14; inclusive, so two
    /// branches answered exactly half a TTL apart converge instead of alternating).
    fn half_stale(&self, key: &AnswerKey, now: ElapsedMillis) -> bool {
        self.cache.get(key).is_some_and(|cached| {
            now.as_u64() >= cached.at.as_u64().saturating_add(GH_TTL_MILLIS / 2)
        })
    }

    /// The reset `key` is held until: its last host's, while that host is suspended.
    fn held_until(&self, key: &AnswerKey) -> Option<Timestamp> {
        self.last_hosts
            .get(key)
            .and_then(|host| self.suspended.get(host))
            .copied()
    }

    /// With nothing callable due at `now`: wait for the first instant something will be — a held
    /// branch's host reset, or an answer's TTL end, a branch whose last host is suspended past its
    /// TTL waiting for that reset — or for a new ask when nothing is answered or held.
    fn next_due(
        &self,
        asked: &[(AnswerKey, TipFingerprint, BranchEpoch)],
        now: ElapsedMillis,
        wall: Timestamp,
    ) -> GhStep {
        asked
            .iter()
            .filter_map(|(key, tips, epoch)| {
                let reset = self.held_until(key).map(|until| {
                    let wait = u64::try_from(until.as_millis().saturating_sub(wall.as_millis()))
                        .unwrap_or(u64::MAX);
                    now.as_u64().saturating_add(wait)
                });
                if self.due(key, tips, *epoch, now) {
                    return reset;
                }
                let expiry = self
                    .cache
                    .get(key)
                    .map(|cached| cached.at.as_u64().saturating_add(GH_TTL_MILLIS))?;
                Some(reset.map_or(expiry, |reset| reset.max(expiry)))
            })
            .min()
            .map_or(GhStep::Idle, |at| GhStep::WaitUntil(ElapsedMillis::new(at)))
    }

    /// The next step at `now` (monotonic) and `wall` (the wall clock, for the rate window).
    /// A step it returns is in flight until [`Self::resolutions_ended`] or [`Self::answered`];
    /// while one is, this answers [`GhStep::Idle`].
    pub fn next_call(&mut self, now: ElapsedMillis, wall: Timestamp) -> GhStep {
        if self.in_flight.is_some() {
            return GhStep::Idle;
        }
        let asked = self.asked();
        self.suspended.retain(|_, until| wall < *until);
        self.last_hosts
            .retain(|key, _| asked.iter().any(|(asked_key, _, _)| asked_key == key));
        // A resolution waits for its call only while the same key is asked under the same epoch,
        // and never for a suspended host.
        let suspended = &self.suspended;
        self.resolved.retain(|key, (push, epoch)| {
            !suspended.contains_key(&push.repo.host)
                && asked
                    .iter()
                    .any(|(asked_key, _, asked_epoch)| asked_key == key && asked_epoch == epoch)
        });
        let due: Vec<&(AnswerKey, TipFingerprint, BranchEpoch)> = asked
            .iter()
            .filter(|(key, tips, epoch)| {
                self.due(key, tips, *epoch, now) && self.held_until(key).is_none()
            })
            .collect();
        if due.is_empty() {
            self.resolved.clear();
            return self.next_due(&asked, now, wall);
        }
        if let Some(last) = self.last_call {
            let gap_ends = last.as_u64().saturating_add(GH_CALL_GAP_MILLIS);
            if now.as_u64() < gap_ends {
                self.resolved.clear();
                return GhStep::WaitUntil(ElapsedMillis::new(gap_ends));
            }
        }
        // R14: the due branches first, then their projects' half-stale siblings.
        let carried = asked.iter().filter(|(key, tips, epoch)| {
            !self.due(key, tips, *epoch, now)
                && self.held_until(key).is_none()
                && self.half_stale(key, now)
                && due.iter().any(|(due_key, _, _)| due_key.crypt == key.crypt)
        });
        let wanted: Vec<&(AnswerKey, TipFingerprint, BranchEpoch)> =
            due.iter().copied().chain(carried).collect();
        let unresolved: Vec<&(AnswerKey, TipFingerprint, BranchEpoch)> = wanted
            .iter()
            .filter(|(key, _, _)| !self.resolved.contains_key(key))
            .take(GH_BRANCHES_PER_CALL)
            .copied()
            .collect();
        if !unresolved.is_empty() {
            let keys: Vec<AnswerKey> = unresolved.iter().map(|(key, _, _)| key.clone()).collect();
            self.in_flight = Some(InFlight::Resolving(
                unresolved
                    .into_iter()
                    .map(|(key, tips, epoch)| (key.clone(), (tips.clone(), *epoch)))
                    .collect(),
            ));
            return GhStep::Resolve(keys);
        }
        let Some(repo) = due
            .first()
            .and_then(|(key, _, _)| self.resolved.get(key))
            .map(|(push, _)| push.repo.clone())
        else {
            return GhStep::Idle;
        };
        let mut branches = Vec::new();
        for (key, tips, epoch) in wanted {
            if branches.len() == GH_BRANCHES_PER_CALL {
                break;
            }
            let Some((push, _)) = self.resolved.get(key) else {
                continue;
            };
            if push.repo != repo {
                continue;
            }
            branches.push((
                key.clone(),
                push.pushed_branch.clone(),
                tips.clone(),
                *epoch,
            ));
        }
        for (key, _, _, _) in &branches {
            self.resolved.remove(key);
        }
        self.in_flight = Some(InFlight::Calling);
        self.last_call = Some(now);
        GhStep::Call(RepoCall { repo, branches })
    }

    /// One resolution [`GhStep::Resolve`] asked for has finished at `now` (R34, R44). On `Ok`, the
    /// branch waits for its call, and its host is remembered as the one it last resolved to. On
    /// `Err`, the fixed reason **is** its answer — a Known one replaced (R16) — and no call names
    /// it until its next refresh; the returned round carries that answer to the shell under the
    /// epoch it was asked under. A key the step did not name, or already reported, changes
    /// nothing.
    pub fn on_resolved(
        &mut self,
        key: &AnswerKey,
        resolved: Result<ResolvedPush, GhUnknown>,
        now: ElapsedMillis,
    ) -> Option<GhRound> {
        let Some(InFlight::Resolving(pending)) = self.in_flight.as_mut() else {
            return None;
        };
        let (tips, epoch) = pending.remove(key)?;
        let asked = key.clone();
        match resolved {
            Ok(push) => {
                self.last_hosts
                    .insert(asked.clone(), push.repo.host.clone());
                self.resolved.insert(asked, (push, epoch));
                None
            }
            Err(reason) => {
                self.last_hosts.remove(&asked);
                self.resolved.remove(&asked);
                self.cache.insert(
                    asked.clone(),
                    Cached {
                        tips,
                        epoch,
                        at: now,
                    },
                );
                Some(GhRound {
                    answers: vec![(asked, epoch, PrAnswer::Unknown(reason))],
                    rate: None,
                })
            }
        }
    }

    /// The resolution step has ended — every key reported, or the driver's clock bound reached
    /// ([`GH_RESOLVE_BUDGET_MILLIS`]). A key it did not report is still due and is resolved by the
    /// next step.
    pub fn resolutions_ended(&mut self) {
        if matches!(self.in_flight, Some(InFlight::Resolving(_))) {
            self.in_flight = None;
        }
    }

    /// The call [`GhStep::Call`] started has finished at `now` with `round`: each answer is held
    /// under exactly the key, tips and epoch the call named — so one asked under tips that have
    /// since changed is due again at once — and a rate-limit answer naming its reset (a refusal,
    /// or an answer below [`GH_RATE_FLOOR`], [`GhRound::of_call`]) suspends the call's host until
    /// then.
    pub fn answered(&mut self, call: RepoCall, round: &GhRound, now: ElapsedMillis) {
        self.in_flight = None;
        let host = call.repo.host;
        for (key, _, tips, epoch) in call.branches {
            self.cache.insert(
                key,
                Cached {
                    tips,
                    epoch,
                    at: now,
                },
            );
        }
        let refused = round
            .answers
            .iter()
            .filter_map(|(_, _, answer)| match answer {
                PrAnswer::Unknown(GhUnknown::RateLimited {
                    resume_at: Some(reset),
                }) => Some(*reset),
                PrAnswer::Off
                | PrAnswer::NotAsked
                | PrAnswer::NotApplicable(_)
                | PrAnswer::Unknown(_)
                | PrAnswer::Known { .. } => None,
            });
        let below_floor = round
            .rate
            .as_ref()
            .filter(|rate| rate.remaining < GH_RATE_FLOOR)
            .map(|rate| rate.reset_at);
        if let Some(reset) = refused.chain(below_floor).max() {
            let held = self.suspended.entry(host).or_insert(reset);
            *held = (*held).max(reset);
        }
    }
}

/// R46: per worktree, the [`BranchEpoch`] the shell renews whenever an accepted tick shows it on
/// another branch than the previous accepted tick did — another branch, detached, or gone and
/// back — from one counter that never repeats.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct BranchEpochs {
    next: u64,
    seen: BTreeMap<ChamberId, Option<BranchName>>,
    epochs: BTreeMap<ChamberId, BranchEpoch>,
}

impl BranchEpochs {
    /// No worktree seen yet.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            next: 0,
            seen: BTreeMap::new(),
            epochs: BTreeMap::new(),
        }
    }

    /// One accepted tick's listing: every worktree it shows on another branch than the previous
    /// accepted tick did (or did not show at all) takes a fresh epoch; a worktree it does not
    /// show is forgotten, so its return is a change too.
    pub fn observe(&mut self, listing: &Derived) {
        let mut seen = BTreeMap::new();
        for chamber in listing.crypts.iter().flat_map(|crypt| &crypt.chambers) {
            seen.insert(chamber.id.clone(), chamber.branch.clone());
        }
        let mut epochs = BTreeMap::new();
        for (chamber, branch) in &seen {
            let same = self.seen.get(chamber) == Some(branch);
            let epoch = match self.epochs.get(chamber) {
                Some(epoch) if same => *epoch,
                Some(_) | None => {
                    self.next = self.next.saturating_add(1);
                    BranchEpoch::new(self.next)
                }
            };
            epochs.insert(chamber.clone(), epoch);
        }
        self.seen = seen;
        self.epochs = epochs;
    }

    /// Each listed worktree's current epoch.
    #[must_use]
    pub const fn map(&self) -> &BTreeMap<ChamberId, BranchEpoch> {
        &self.epochs
    }
}

/// The shell's view of the `gh` lane (R17), lent to every frame through the cockpit
/// facts: each answer under the key and epoch it was asked under, each host's latest rate
/// reading, and whether the lane is on at all.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GithubFacts {
    /// Each answer, keyed (project, worktree, local branch), with the epoch it was asked under.
    pub answers: BTreeMap<AnswerKey, (PrAnswer, BranchEpoch)>,
    /// Each GitHub host's latest call's rate reading; empty before any.
    pub last_calls: BTreeMap<GithubHost, RateReading>,
    /// `config.toml` `[github] pull_requests`: `false` means no `gh` process ever starts and
    /// every askable branch reads [`PrAnswer::Off`].
    pub pull_requests: bool,
}

impl Default for GithubFacts {
    fn default() -> Self {
        Self::NONE
    }
}

impl GithubFacts {
    /// No answers yet, no call yet, the lane on (the default configuration).
    pub const NONE: Self = Self {
        answers: BTreeMap::new(),
        last_calls: BTreeMap::new(),
        pull_requests: true,
    };

    /// R46, on every accepted tick, drawn or not; starts no process. Drops each answer whose
    /// worktree `listing` no longer shows on that answer's branch, or whose epoch is older than
    /// the worktree's.
    pub fn observe(&mut self, listing: &Derived, epochs: &BTreeMap<ChamberId, BranchEpoch>) {
        self.answers
            .retain(|key, (_, epoch)| current(key, *epoch, listing, epochs));
    }

    /// R46, on every `Wake::Github`: keeps each answer only if its epoch is its worktree's
    /// current one and `listing` still shows the worktree on that branch; discards the rest.
    /// Each host's rate reading is kept whatever the answers.
    pub fn accept(
        &mut self,
        round: GhRound,
        listing: &Derived,
        epochs: &BTreeMap<ChamberId, BranchEpoch>,
    ) {
        for (key, epoch, answer) in round.answers {
            if current(&key, epoch, listing, epochs) {
                self.answers.insert(key, (answer, epoch));
            }
        }
        if let Some(rate) = round.rate {
            self.last_calls.insert(rate.host.clone(), rate);
        }
    }

    /// The answer the detail pane and the `i` overlay draw for `chamber` of `crypt`: its
    /// applicability first (R25: a row that cannot be asked says why, with no call), then
    /// [`PrAnswer::Off`] when the lane is off, then the answer held for its current branch, or
    /// [`PrAnswer::NotAsked`].
    #[must_use]
    pub fn answer(&self, crypt: &CryptId, chamber: &Chamber) -> PrAnswer {
        match pr_applicability(chamber) {
            PrApplicability::Inapplicable(why) => PrAnswer::NotApplicable(why),
            PrApplicability::Unknown(reason) => PrAnswer::Unknown(reason),
            PrApplicability::NotAsked => PrAnswer::NotAsked,
            PrApplicability::Ask(branch) => {
                if !self.pull_requests {
                    return PrAnswer::Off;
                }
                let key = AnswerKey {
                    crypt: crypt.clone(),
                    chamber: chamber.id.clone(),
                    branch,
                };
                self.answers
                    .get(&key)
                    .map_or(PrAnswer::NotAsked, |(answer, _)| answer.clone())
            }
        }
    }
}

/// Whether an answer under `key` asked under `epoch` is still the worktree's: `epoch` is its
/// current one, and `listing` shows it on that branch in that project.
fn current(
    key: &AnswerKey,
    epoch: BranchEpoch,
    listing: &Derived,
    epochs: &BTreeMap<ChamberId, BranchEpoch>,
) -> bool {
    epochs.get(&key.chamber) == Some(&epoch)
        && listing.crypts.iter().any(|crypt| {
            crypt.id == key.crypt
                && crypt.chambers.iter().any(|chamber| {
                    chamber.id == key.chamber && chamber.branch.as_ref() == Some(&key.branch)
                })
        })
}
