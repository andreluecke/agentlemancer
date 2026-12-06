# ADR-0032: Read-only git facts, and the lanes that learn them

**Status**: Accepted; amended 2026-10-17, 2026-10-20 and 2026-11-08
**Date**: 2026-10-14 (Arc 15)
**Amends**: ADR-0024 (two new probe classes in the gather worker, each with its own cache and
cadence) and ADR-0016 (its cost rule now also bounds worktree facts).
**Authority**: the operator's intent for Arc 15; the operator's rulings U3 and V6 and their answer
on the base branch (`main`, else `master`); measurements taken with git 2.56.0 on 2026-10-07, and
the step0 review's reproductions.

## Context

ADR-0031 gives every worktree a row, so each row needs to say where its work stands:
- local-only or pushed, and ahead/behind;
- merged (squash merges included), or empty;
- dirty or untracked;
- lines changed.

All of this is local git knowledge. It is learned **inside the operator's own repositories**,
which agentlemancer only observes (prime directive, ADR-0001). The only git write agentlemancer has ever made
is the confirmed archive (ADR-0020). This record adds none.

## Decision

### Every call is read-only: argv, environment and configuration

Every git invocation in this record is built by one builder in `agentlemancer-system`'s new
`worktree_probe` module and run through the existing `run_with_timeout`.

**The child environment is built, not inherited** (step0-r5 F-1). The builder clears the
environment and passes on only an allowlist: `PATH`, `HOME`, `XDG_CONFIG_HOME`, `LANG`, `LC_ALL`,
`LC_CTYPE` and `TZ`, each when set, plus the guard variables below. No inherited `GIT_*` variable
reaches a probe, so `GIT_DIR`-style relocation (today's denylist in `repo_probe.rs`, whose
existing calls are unchanged) and every legacy or Trace2 tracing variable (`GIT_TRACE`,
`GIT_TRACE_PERFORMANCE`, `GIT_TRACE_SETUP`, `GIT_TRACE2*` …) are closed by construction rather
than by naming each one. The guards below each close a write or execution path measured in a
review round:

| guard | closes |
|---|---|
| `--no-optional-locks` (argv; git exports `GIT_OPTIONAL_LOCKS=0` to its children) | `status` refreshing and **writing the index** (git-status(1), "BACKGROUND REFRESH") |
| `-c core.fsmonitor=false` (argv) | a configured builtin fsmonitor starting its daemon, which creates a socket inside `.git` |
| `-c log.showSignature=false` (argv, every call) and `--no-show-signature` (every `log` and `reflog show`) | a repository's `log.showSignature` running the configured `gpg.program` on a signed commit in a range (reproduced in step0-r4: a marker-writing verifier ran under the raw `log`; with `--no-show-signature` it did not) |
| `GIT_NO_LAZY_FETCH=1` (environment, every call) | a **partial clone** lazily fetching missing blobs from its promisor remote, which is a network call and an object write (reproduced: `diff --shortstat` in a `blob:none` clone added a pack; with the variable set it exits 128 and writes nothing). A call that fails this way is Unknown |
| `diff`: `--no-ext-diff --no-textconv` | repository-configured diff programs |
| `status`: `--ignore-submodules=all` | recursion into submodules, each with its own configuration |
| `--no-pager` (argv, every call); `GIT_TRACE2=0`, `GIT_TRACE2_EVENT=0`, `GIT_TRACE2_PERF=0` (environment, every call, belt to the cleared environment) | a configured `core.pager`/`pager.<cmd>` program (stdout is a pipe, so git should not page, but the option makes that a property of the argv); system or global `trace2.*Target` settings making git write trace files. Legacy `GIT_TRACE*` file targets come only from the environment, which is cleared |
| `--no-replace-objects` (argv, every call) | `refs/replace/*` changing what an OID's history means between two probes (reproduced in step0-r5) |
| `GIT_GRAFT_FILE=/dev/null` (environment, every call) | a legacy `.git/info/grafts` file changing what an OID's history means (reproduced in step0-r6: guarded ancestry flipped 0 → 1 with refs and shallow state unchanged; with this guard it stays 0) |
| `status`: **every configured clean or process filter is disabled**. Before `status`, the fact lane reads the repository's effective filter configuration with the discovery query below. When any driver is configured, `status` runs with `-c filter.<name>.clean= -c filter.<name>.process= -c filter.<name>.required=false` for each, and the **changed** count is **Unknown** ("a clean filter is configured; agentlemancer does not run it"), because an unfiltered comparison could call a clean file modified. Untracked and conflicted counts stay known. **Residual race, accepted by the operator (2026-10-14, step0-r2 F-1 option (a)):** a filter configured in the milliseconds between that read and the `status` call is not seen by the read and can run once. No git option disables every filter, so no status-based count can close this window | a repository's clean filter running on observation (reproduced: a marker-writing filter ran under `status` with both leading options set) |

**The filter discovery query**, verbatim (outside the table, because a table cell would need its
pipe escaped, and an escaped pipe in a POSIX extended regex is a literal pipe that matches nothing;
step0-r9 reproduced exactly that miss):

```
git … config --get-regexp '^filter\..*\.(clean|process)$'
```

Exit 0 with output names drivers; exit 1 with empty output means none is configured; any other
result makes the changed count Unknown and `status` is not run. Slice 1's marker fixture drives
suppression from this query's real output, never from driver names it already knows. The tracked
file is changed at the same size, with its cached stat invalidated, so `status` really reaches the
clean comparison.

**The audit behind this table** (git-config(1), 2026-10-14, after the step0-r4 finding showed a
second path): the configuration keys that can make these read-only subcommands start a program or
write a file are:
- `core.fsmonitor`;
- `filter.*` (status);
- `diff.external`, `diff.<driver>.command` and `diff.<driver>.textconv`;
- `log.showSignature` with `gpg.program`;
- `core.pager` and `pager.*`;
- `trace2.*`.

Each is closed above, except the accepted filter race. The keys that only fire on network
operations (`credential.*`, `core.sshCommand`, `uploadpack.*`, `remote.*`) cannot fire while a
lazy fetch is refused and nothing fetches. None of the subcommands used runs hooks, and `alias.*`
cannot shadow a builtin. Slice 1's fixture configures each closed key with a marker-writing
program and asserts that no marker appears.

The lazy-fetch guard needs git ≥ 2.44, which introduced `GIT_NO_LAZY_FETCH`. The fact lane reads
`git version` once per process. On an older git, every fact that reads blobs (squash detection,
lines, dirty) is Unknown ("git < 2.44 cannot refuse a lazy fetch"). Refs-only facts stay known.

A test pins the builders:
- no argv lacks the leading options (`--no-optional-locks`, `--no-pager`,
  `--no-replace-objects`, `-c core.fsmonitor=false`, `-c log.showSignature=false`);
- no child environment holds anything outside the allowlist, and none lacks
  `GIT_NO_LAZY_FETCH=1` or `GIT_GRAFT_FILE=/dev/null` (the fixture sets `GIT_TRACE`,
  `GIT_TRACE_PERFORMANCE`, `GIT_TRACE_SETUP` and `GIT_DIR` in the parent and asserts that no
  marker file appears and no answer changes);
- every `diff`, `status`, `log` and `reflog show` argv carries its own guards;
- no argv names `fetch`, `ls-remote`, `merge-tree`, `commit-tree`, `gc`, `maintenance`,
  `update-ref`, `worktree add|remove|prune|move|lock|repair`, `push`, `pull`, `checkout`, `switch`
  or `reset`.

The archive's own `worktree remove` (ADR-0020) stays in its own module, untouched. **Never
automatic:** fetch, `ls-remote`, any network call, and any command that writes refs or objects
(`merge-tree --write-tree` writes tree objects).

### The facts, each with the cheapest honest method

Every fact is a typed value:
- `Known` (with the monotonic instant it was learned);
- `Unknown` (git was asked, and failed or timed out, with the reason);
- `NotAsked` (no lane has reached it yet);
- `NotApplicable` with its reason (a plain-folder row has no git facts at all, V2; the main
  checkout has no creation time; a bare hub's own row has no working tree; the base branch's own
  merged and lines facts). The overlay states the reason, never "plain folder" for a repository.

A failed or timed-out call makes **that** fact Unknown. Its row still shows, and the other facts
of the row are unaffected.

| fact | method | Unknown when |
|---|---|---|
| **worktrees** | `worktree list --porcelain -z` per project: path, HEAD, branch, `detached`, `bare`, `locked`, `prunable` (git's own flag, kept as a fact) | the call fails. The project's **last successful listing** is kept and marked stale with the reason. A row leaves only when a later successful listing no longer names it, and ADR-0031's Card-proven rows remain as well |
| **folder exists** | `fs::metadata(path)` (it follows symlinks) per drawn path, listed or Card-proven (carried per path beside the listing, never inside it: step0-r8), then `is_dir()`: **present** only for a directory, a symlink to a directory included; **gone** on `NotFound`, a dangling symlink included; **Unknown** with the reason for a non-directory occupant ("not a directory") or any other I/O error (step0-r9). Independent of `prunable`: a **locked** worktree whose folder was deleted is listed without `prunable` (reproduced) and still reads gone | a non-directory at the path, or any I/O error other than not-found |
| **created** | birth time (`Metadata::created`, i.e. `statx` btime) of the admin dir `$GIT_COMMON_DIR/worktrees/<id>/`, the id read from the worktree's `.git` file | the filesystem has no btime, or `.git` is unreadable. The main checkout has no admin dir and is ordered first anyway |
| **base** (V6) | from the same `for-each-ref` (below): the **local** branch named by `refs/remotes/origin/HEAD`'s target, or that remote-tracking ref itself when no such local branch exists; without `origin/HEAD`, `main`, else `master` (the operator's ruling) | none resolves: then merged and lines are Unknown for every worktree of the project |
| **pushed / local-only** | one `for-each-ref --format=<refname, objectname, upstream, upstream:track, symref> refs/heads refs/remotes` per project. **Pushed** = a `refs/remotes/<r>/<b>` exists for the branch's own name *b*. **An upstream is not "pushed"**: a branch tracking `origin/main` is local-only, with a note that it tracks `origin/main` | the call fails. A detached HEAD has no branch fact |
| **ahead / behind** | per pushed remote branch: from `%(upstream:track)` when the upstream *is* that ref, else `rev-list --left-right --count b...<r>/b` (fact lane). As old as the last fetch; the overlay says "as of the last fetch" | the call fails |
| **in the base** (true merge or fast-forward) | `merge-base --is-ancestor <sampled branch OID> <sampled base OID>` per drawn branch (fact lane): exit 0 is true, exit 1 is false, anything else is Unknown. Both answers come from the sampled commits, so a branch that moves while agentlemancer looks cannot drop out of a filtered listing and read "not merged" (step0-r4) | no base, or the call fails |
| **empty vs merged** (for a branch in the base) | `reflog show --no-show-signature --format=%H%x00%gs refs/heads/<b>`, then `merge-base --is-ancestor` (fact lane). The **creation record** is the oldest retained entry, **only if** its subject begins `branch: Created from`. Its hash is the created-at commit *C*. **Empty** when the tip equals *C*. **Merged** when the tip differs from *C* **and** the newest retained entry after creation that records a commit of the branch's own (subject beginning `commit`, i.e. `commit:`, `commit (amend)` or `commit (merge)`; or `cherry-pick`; `revert`; or `merge ` with "Merge made by") names a commit that **is an ancestor of the tip** (`merge-base --is-ancestor <that commit> <tip>`). The tip is in the base, so that work is in the base too. Anything else is Unknown | no creation record (missing, expired, partly expired, `core.logAllRefUpdates=false`); the tip moved since creation with no own-work record (e.g. `branch -f` to a moved base, a fast-forward pull); or the newest own work is **not** in the tip (own work discarded by `branch -f` / `reset`, reproduced in step0-r2) |
| **squash-landed** (landed blobs) | for a branch not in the base: `merge-base <base> <b>`, then `diff --raw --no-abbrev -z <mb> <b>`, then `log --no-show-signature --raw --no-abbrev -z --format= <mb>..<base>`. Each `(path, blob)` the branch introduces that `mb..base` also introduces has **landed**. N of M landed reads **merged** when N = M > 0, **N/M** when 0 < N < M, and **unmerged** when N = 0 | no base, `in_base` Unknown, or any of the three calls fails |
| **dirty / untracked** | `status --porcelain=v2 -z --untracked-files=normal --ignore-submodules=all` per worktree: changed, untracked and conflicted counts, each its own answer | the call fails. Changed is also Unknown under a configured filter (above). **Never "dirty" on failure**: workmux's `is_dirty: true` on error is rejected |
| **lines changed** | `diff --shortstat --no-ext-diff --no-textconv <base>...HEAD` per worktree, i.e. committed work against the merge base. Tree-to-tree, so no filter runs | no base, or the call fails |

### Every history probe is bound to the commits the refs lane sampled

A ref can move between the refs lane's sample and a fact-lane probe, and move back. The
step0-r3 review reproduced exactly this: a squash landed on `main` and was reset away, leaving the
ref listing byte-identical but a named-ref probe reading `1/1`. So in the table above, `<base>`,
`<b>`, `<tip>` and `HEAD` are **the OIDs the refs lane sampled**, never ref names:
- the base's sampled tip;
- the branch's sampled tip;
- the worktree's listed `HEAD`.

`merge-base`, `diff`, `log`, `rev-list` and `--shortstat` take those OIDs, so their answers are
true of exactly the commits their cache key names. That includes `in_base` (above), which is an
ancestry question about two sampled OIDs, never a filtered ref listing. The one piece of evidence
that only exists per ref name is checked against the sample: **the reflog** counts only when its
newest entry's hash equals the sampled tip.

When that check fails, the fact is Unknown ("the ref moved while agentlemancer looked") and is retried
next time. The fixture moves and restores a ref between the two lanes (a controlled runner, no
sleeps), including a branch moved away and back during the fact lane, and asserts that no answer
is bound to the wrong commits.

**What is cached by tips, and what is not.** A tree or graph answer (landed blobs, lines,
ahead/behind, `in_base`) is a fact about immutable sampled OIDs **in a complete, unreplaced
history**, so it is keyed by them and kept. Three things can change what an OID's history means
without moving any OID, all reproduced in review:
- **replace refs** (step0-r5). `--no-replace-objects` on every call means they never take part.
- **legacy grafts** (step0-r6). `GIT_GRAFT_FILE=/dev/null` on every call means they never take part.
- **a shallow clone**, whose history ends at its shallow boundary. The refs lane reads
  `rev-parse --is-shallow-repository` per project. In a shallow repository every graph answer
  (`in_base`, empty vs merged, landed blobs, lines, ahead/behind) is **Unknown** ("shallow clone:
  history incomplete"), never Known, so no shallow answer is ever cached. Unshallowing only adds
  history, so nothing proven before it becomes false.

**A reflog-derived answer (empty vs merged) is not keyed by tips**: a branch can be deleted and
recreated at the same tip with a different history of its own (reproduced in step0-r4: Empty
became Merged with every OID unchanged). It is therefore refreshed on the fact lane's **10 s** TTL
like `status`. An Unknown is never cached past its TTL.

The main checkout's branch *is* usually the base. Its merged and lines facts are "is the base",
not Unknown.

### Two lanes in the gather worker (ADR-0024)

Both run inside the one gather worker. Neither runs on the UI thread, and both are bounded in
count and clock (ADR-0016's rule: measure the gate first, visible rows only, bounded twice, the
cache is the anti-starvation mechanism).

| lane | what | cadence and cache | bound |
|---|---|---|---|
| **refs** (per project) | `worktree list`, `for-each-ref` and `rev-parse --is-shallow-repository`, always, because ownership needs the complete set (ADR-0031). **Per-worktree filesystem reads** (folder presence, btime, `.git`) only for the rows **this gather draws** (step0-r5 F-4). The worker already runs a provisional reconcile on every gather (ADR-0024, for screen planning). Rule G's visibility decision needs only the listing, the hide state (glob, hidden projects) and this gather's own occupancy (Raised Cards, and all-candidate liveness). So the worker decides the drawn rows first and reads metadata only for them, in the same gather, with no lag. Which rows are drawn follows ADR-0031 exactly: V8 rows of a hidden project only while occupied, never an unoccupied sibling; a row whose occupancy ended this gather is not read. A row that is not drawn has its metadata NotAsked. A btime once learned is kept in the retained topology, so a later failed read does not move the row (step0-r5 F-6) | a per-project **freshness** cache with a **5 s** TTL, like `RepoCache`, cleared when the set of known projects changes and by the existing `RepoCacheInvalidator` generation (every attempted `RemoveWorktree`). **Retained topology is a separate store** that no TTL, invalidation or unrelated project change clears (ADR-0031, "Which worktrees get a row"): per known Crypt, its last successful listing and each row's learned btime, removed only by a successful listing that no longer names a row, or by the Crypt leaving the known set for an affirmative reason | about 7 ms per project, measured. Projects are few; the per-call deadline below still applies |
| **facts** (per worktree) | filter config, status, shortstat, `in_base`, landed blobs, reflog, `rev-list` | status, shortstat and the reflog-derived answer: **10 s** TTL per worktree. `in_base`, landed blobs and `rev-list` answers that are *Known* are keyed by the sampled OIDs they read. An Unknown is retried after the TTL | **4 worktrees per gather and a 100 ms lane deadline.** Only rows on screen: the UI plans them from the last frame, as the Finder's enrichment does, with the info overlay's worktree first. **Before any call, that plan is intersected with this gather's provisional drawn Chambers** (step0-r6): a row the last frame drew but this gather does not (its last V8 occupant died, its project was hidden) gets no git call, exactly as it gets no metadata read |

**The deadline is absolute, and every subprocess gets what is left of it.** The lane computes one
deadline when it starts. Every git call it makes is given `min(CALL_TIMEOUT, remaining)` as its
`run_with_timeout` timeout, and the lane checks the deadline between calls. A call cut short by
the deadline makes its fact Unknown ("cut short by the fact lane's deadline"). A worktree the lane
did not reach stays NotAsked, or keeps its previous answer. The runner's kill-and-reap after a
timeout costs a few milliseconds beyond the deadline. `gent doctor` reports the lane's measured wall
time, so that overshoot is visible rather than assumed. The refs lane uses the same mechanism with
the full 2-second `CALL_TIMEOUT`.

**Revised 2026-10-17 by ruling R24 (Arc 17).** The table's
facts row and the paragraph above stand as the record of what Arc 15 shipped: past its 10 s TTL a
worktree's report was forgotten, so a row the lane did not reach, or whose refresh the deadline cut,
read NotAsked (or a partial answer) until a later probe completed. With more rows on screen than
the lane completes in a TTL, the rows flickered between their answers and `…`, and a cut row,
always asked last with what the others left, never completed. Since R24 the 10 s TTL is a refresh
interval, not an expiry: the last **whole** report — one answered within the deadline, Unknowns
included — is kept while its cache key (the sampled `HEAD`, branch, tips, remotes, base and shallow
answer) still holds, and is served with the instants it was learned whenever this gather does not
produce a whole new one. A report about a key the refs lane no longer samples is dropped, never
served; a row with no whole answer yet behaves as before. Due rows are asked in a new order: rows
never attempted for their current key first, in plan order; then every other due row, longest
waiting first, where a row waits since its kept answer was learned or since its last attempt that
had the whole lane (it was asked first in its gather); a cut that only got what earlier rows left
does not reset that (at the same instant a row with no whole answer goes first, then the older
answer, then plan order). A row that keeps exhausting even the whole lane goes to the back after
each try, so it still cannot starve the others, and a row cut with what others left waits its way
to the front and is then asked with the whole lane. The list's cells draw a kept answer as they
draw a fresh one; L's detail pane and `i` show its age once it is past twice the refresh (R21).

**Revised 2026-10-20 by bugfix-2 (D3) — Accepted (Step 0
approved, S0; built in slice 3).** Measured on 2026-10-20 (a 16-core desktop, git 2.56, a machine shared
with builds), the premise of the rejected "dedicated slow thread" below — no fact here costs more
than a few milliseconds per call — does not hold:
- `status` costs 35–45 ms over a stat-stale index of ~1 000 files, and up to ~1 s in a freshly
  checked-out 64 000-file tree. agentlemancer never refreshes an index (`--no-optional-locks`), so the
  cost lasts until something else runs git there.
- `log --raw <merge base>..<base>` costs 160–430 ms (up to 1.4 s under load) for a branch
  1 000–3 000 commits behind its base.
- Every call cost at least 5 ms whatever git did, because `run_with_timeout` noticed a child's
  exit on a 5 ms poll.

A row slower than the lane was cut every gather and asked again from its first call, forever.
Three changes, the 100 ms deadline unchanged:
1. `run_with_timeout` waits on the child's pipes, then reads its exit: a 0.5 ms call costs
   ~0.5 ms, not 5.
2. The lane keeps each answer under what it was read from, as the table above always said. A
   Known `in_base`, landed state, lines and ahead/behind are kept while the refs lane samples the
   OIDs they read, and only while the shallow answer is Known `false` (they read history); a
   Known last commit is kept while HEAD is the one it was read at, shallow or not. Status, the
   reflog-derived merged/empty and every Unknown are asked again 10 s after they were asked. A cut
   keeps what it answered. A row without a whole answer asks only what is missing, so it is whole
   within as many whole-lane attempts as it has facts. The served report and the order of R24 are
   unchanged.
3. A fact the deadline cuts while it is the first thing the gather's first row asks has had the
   lane to itself. It is kept as Unknown ("cut short by the fact lane's deadline") and asked again
   once per TTL, not every gather.

The thread stays rejected: with these, a slow fact costs the lane once per TTL, not once per
gather. The deadline is revisited only on measurements taken after them. The measuring bench is
kept in the maintainers' private process records. The detail pane draws no age on the answers
(2) keeps by their OIDs (lines, ahead/behind, last commit): ADR-0035's bugfix-2 addendum.

**As built (bugfix-2 slice 3, 2026-10-20).**
- (1) `run_with_timeout`'s wait is `await_completion` (both pipes until the deadline, then the
  exit on a 1 ms fallback poll), tested apart from any process with recording closures. **Kill
  before reap**, corrected by the Step 0 review (C4): before this slice it was *not* structural —
  the 5 ms poll's `try_wait` reaped an exited child before the drain-timeout branch sent the group
  kill. Now the exit is read (and the child reaped) only once both pipes have closed; with a pipe
  still open at the deadline the group is killed first and reaped after (`reap_after_kill`). On
  Linux a process-group id is not reused while the group has any member, and the unreaped child —
  running or a zombie — is one, so the kill reaches that group or nobody. The residual: a pipe
  holder that left the group (`setsid`) is out of reach of the kill, as before. A child reaped
  after the kill that reads as `SIGKILL` is reported as timed out; one that died of its own
  `SIGKILL` inside the bound while a grandchild held a pipe reads the same, because `std` offers no
  `waitid(WNOWAIT)`.
- (2) `WorktreeLaneState` keeps per-fact answers beside the whole report; the probe takes them
  through `resume_chamber` (`PriorAnswers`) and reports what it asked (`ChamberProbe::asked`, from
  a count of every call `ask` is handed). A graph answer is not offered while history is not Known
  complete, but it is not dropped either, so it is served again once history is complete. A row
  the lane does not reach that holds per-fact answers but no whole report reads those answers
  (`recall_chamber`) rather than NotAsked (review C3). `FactLaneOutcome::cut` names the rows whose
  attempt was cut, which the bench reads instead of searching report text (review C5).
- (3) as written. Measured on the agentlemancer repository, three interleaved pairs at CPU PSI 7–40 %:
  cheap calls 0.5–2.0 ms p50 (5.3 before); no row never whole in 60 gathers (6 before in one
  pair); git time per 60 gathers 3.2 / 0.8 / 5.0 s against 6.4 / 4.5 / 6.2 s. The 100 ms deadline
  is unchanged.

Accepted and stale gathers commit or discard both caches exactly as ADR-0024 does for `RepoCache`.
The tick trace and `gent doctor`'s `== Tick cost ==` gain two add-only rows, `per-project git` and
`worktree facts`. They are carried beside `ProbeCosts` as the focus call already is, because the
trace format is add-only.

### What a fact may never claim

- "pushed" from an upstream alone;
- "merged" for a branch without proof of its own work;
- "empty" from an oldest retained reflog entry that is not a creation record;
- "merged" from `in_base` for a squash, or for a partly landed branch;
- "dirty" from a failed `status`, or "clean" from a comparison a filter configured at the read would have
  changed;
- "gone" from a missing `prunable` flag, or "present" from an I/O error;
- anything from a remote's live state: agentlemancer never fetches, so every remote fact is "as of the
  last fetch".

### Testing the prime directive

A hermetic fixture (`git_fixture`, ADR-0021) builds a repository containing:
- a local bare remote (with `uploadpack.allowFilter`) and a `blob:none` partial clone of it;
- linked worktrees, including a nested one and a locked one whose folder is deleted;
- a squash-merged branch, a partly landed branch (two introduced files, exactly one landed: `1/2`),
  a truly merged branch and an empty branch;
- dirty and untracked files;
- a branch tracking `origin/main`;
- a `.gitattributes` clean filter configured to write a marker file;
- **a tracked clean file whose cached stat is deliberately stale** (content unchanged, mtime
  moved after the index was written).

The fixture git children run with a cleared environment: `HOME`, every `XDG_*` and
`PI_CODING_AGENT_DIR` are bound to the fixture, and global and system config are neutralised.
That is the `agentlemancer-e2e` child-environment pattern; `git_fixture.rs` gains it.

After many gathers, a snapshot of every file under the repository and the clone (bytes, mode and
mtime, the `index` included, and no new file such as the filter's marker or a new pack) is
identical to the one taken before. Two negative controls keep each guard load-bearing:
- the same `status` **without** `--no-optional-locks` over the stale-stat file changes the index;
- the same `diff` **without** `GIT_NO_LAZY_FETCH` adds a pack to the partial clone.

Both controls run in a throwaway copy, never in the fixture under test.

## Consequences

- At the operator's measured scale (22 worktrees, 2 repositories), the refs lane costs ~14 ms per
  5 s. The facts lane's deadline is 100 ms per gather. Doctor shows both rows so the claim stays
  checked. Since bugfix-2 a fact that alone outlasts the lane is asked once per 10 s and
  reads Unknown meanwhile.
- Remote facts are only as fresh as the operator's last fetch. The overlay says so.
- Empty vs merged is often Unknown: when the creation record has expired, or when the branch only
  moved by fast-forward. That is the price of never guessing.
- A repository with a configured clean filter (git-lfs, for one) shows its changed count as
  Unknown. agentlemancer will not knowingly run another program's filter to answer a question.
- **The one residual execution path, accepted by the operator:** a filter configured between the
  filter read and the `status` call, a window of milliseconds, can run once. The alternatives
  measured worse: dropping `status` loses the unstaged-edits signal entirely, and also refusing
  repositories whose attributes assign any filter narrows the window without closing it.

## Rejected alternatives

- **`merge-tree --write-tree`** for squash or conflict detection: it writes objects into the
  operator's object store.
- **Whole-branch patch-id**: misses amended squashes (`arc/d49`), and costs 36–387 ms.
- **`git cherry`**: per commit, so it is blind to multi-commit squashes.
- **The oldest retained reflog hash as the creation point**: partial expiry turns a merged branch
  into "empty", and base-only movement turns an empty one into "merged" (both reproduced in the
  step0 review).
- **Running `status` with the repository's filters**: it executes repository-configured programs
  on observation.
- **Size, PR and checks**: Arc 16 (U3, S5).
- **A dedicated slow thread**: with sizes out of scope, no fact here costs more than a few
  milliseconds per call, and the lane deadline bounds the rest, so the existing worker is enough.
  A thread would add a second scheduling path. (Premise revised by bugfix-2: see the revision
  note.)

## Addendum 2026-11-08 — Arc 21 slice 1

Unchanged: the probe never runs `worktree prune` (or any write) and `prunable` is never read as
"gone". ADR-0056's prune is an explicit write behind its own port; its survey reads this ADR's
listing and folder facts, and a folder that cannot be read is unknown, never absent. ADR-0055's loss
set is read through the removal adapter's environment, not this probe's sealed one, because the
probe's counts may differ from git's own refusal.
