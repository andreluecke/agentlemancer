# ADR-0048: GitHub Enterprise hosts for pull request facts

**Status**: Accepted
**Date**: 2026-10-26
**Amends**: ADR-0034's github.com-only clauses — the argv's fixed `--hostname github.com`, the
"a host other than `github.com` → Unknown" bullet of its push-URL table, and its consequence "Only
`github.com`" — and its rate suspension, which becomes per host.

## Context

A worktree whose branch pushes to a GitHub Enterprise Server host (`git@ghe.example.com:o/r.git`)
reads `Unknown — push remote origin is not on github.com`, and its cells read git alone, although
the user's own `gh` is logged in to that host and answers the same read-only GraphQL query there.
The adapter already routes every call with an explicit `--hostname` and strips `GH_HOST` from the
child; only the parser's host check and the fixed argv name `github.com`.

What makes a host a GitHub host has to be decided somewhere. The candidates:

- **Ask `gh`** (`gh auth status --hostname <h>`): a network call per host that reports an offline
  token as invalid — the reason ADR-0034 already rejected it as a gate. `gh auth token -h <h>` is
  local but prints a credential.
- **Read `gh`'s `hosts.yml`**: a second implementation of `gh`'s config-dir resolution
  (`GH_CONFIG_DIR`, `XDG_CONFIG_HOME`, the home default) and a YAML dependency, bypassing the exact
  child environment tests rely on, and blind to a login held only in environment tokens.
- **`GH_HOST`**: names one host, not several, and is stripped so the explicit `--hostname` is the
  only thing that routes a call.
- **`GH_ENTERPRISE_TOKEN` / `GITHUB_ENTERPRISE_TOKEN` present**, or **run `gh` for every
  non-github.com host**: says nothing about *which* hosts are GitHub. The production child
  inherits those variables, and `gh` presents the Enterprise token to whatever non-github.com host
  it is asked about — a push remote on a LAN box or another forge would receive it.
- **An explicit list in `config.toml`**: one add-only key, read once at start like
  `pull_requests`; nothing is probed, nothing is guessed, and no host the user did not name is
  ever sent a request.

## Decision

1. **Recognition is explicit config.** `[github] hosts = ["ghe.example.com", …]` lists the
   Enterprise hosts asked besides `github.com`, which is always a GitHub host. Entries are bare
   hostnames — ASCII letters, digits, `-` and `.` between non-empty labels — stored lower-case,
   duplicates dropped. A value with a scheme, a user (`@`), a port, a path or whitespace, an empty
   one, or one that is not a list of strings refuses startup naming `github.hosts` and the entry
   (Fail at Startup). An unlisted host stays `NotGitHub`: no `gh` process ever runs for it.
2. **The host is part of a repository's identity.** `GithubRepo` carries a `GithubHost`;
   `same_repository`, `RemoteUrl::same_destination`, call grouping and every derived comparison
   include it, so one owner/name on two hosts never shares a call, an answer or a match.
   `parse_remote_url` / `parse_push_urls` take the known host set and read a configured host in
   exactly github.com's measured forms — https (credentials dropped), `ssh://[user@]host[:port]/o/r`,
   scp `[user@]host:o/r`, `.git` stripped; anything else on that host is `UnparsedUrl`.
3. **Routing.** The argv is `gh api graphql --hostname <the repository's host> …`. `GH_HOST` stays
   stripped. The host set reaches every resolver: the `gh` lane (its push resolver holds it, built
   from config where the lane is spawned), `gent worktree remove`'s second proof, and doctor's
   `this folder:` row. The sweep reads the lane's answers and resolves nothing itself.
4. **Rate limits per host.** A refusal naming its reset, or an answer below the 100-point floor,
   suspends calls to that host only; the 1 s gap between call starts stays lane-wide. Which host a
   branch's call goes to is known only after git resolves it, so the schedule remembers the host
   each branch **last resolved to** — never the resolution — and holds a branch whose last host is
   suspended: neither resolved nor called until that reset, then resolved afresh. A branch first
   resolved to a suspended host is resolved once, its resolution dropped. ADR-0034's invariant
   holds: a resolution is never kept across a wait. Each host keeps its own last reading; the `i`
   overlay draws one `GitHub:` line per host, github.com's unchanged and unnamed, an Enterprise
   host's as `GitHub <host>: …`.
5. **Words.** `NotGitHub` names the host and the way to make it one: ``push remote `origin` is on
   gitlab.example (not github.com or a `[github] hosts` entry)`` — the host still minted inert.
   Doctor's `this folder:` row names the host when it is not github.com (`main → asks
   ghe.example.com o/r for main`), and its `github:` config row lists `hosts: github.com, …`.
6. **Unchanged**: the read-only query, its fields, the 10 s timeout, the TTL and cache bounds, the
   classification of `gh`'s outcomes (a host `gh` is not logged in to reads `gh is not logged in`).

## Consequences

- A GitHub Enterprise user adds one line to `config.toml` and restarts; their worktrees read PR
  facts and cells exactly as on github.com, through their own `gh` login and their own rate limit.
- No request reaches a host the user did not name; an inherited Enterprise token is only ever
  presented to a host listed in `[github] hosts` (or to github.com, which `gh` never sends it to).
- A typo'd host matches no push URL, and that host's worktrees keep saying where they push and how
  to make it a GitHub host; a malformed entry refuses startup instead.
- A branch held by a suspended host keeps its last answer — the rate-limit Unknown — until the
  reset; a remote re-pointed to another host meanwhile is followed only then.
- An Enterprise Server too old to know a field of the query is expected to answer with GraphQL
  errors and no data (not observed against a real server); that reads as the existing
  `gh failed (exit 1)` or not-understood Unknown — never a guess. A named "incompatible server"
  reason is left for when such an answer has been measured.
