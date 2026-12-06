# ADR-0034: The pane preview, and PR and checks over `gh`

**Status**: Accepted; amended 2026-10-17 and 2026-10-30; its github.com-only
clauses and its lane-wide rate suspension amended by [ADR-0048](0048-github-enterprise-hosts.md) (2026-10-26): GitHub Enterprise
hosts listed in `[github] hosts`, a suspension per host
**Date**: 2026-10-16 (Arc 16)
**Amends**:
- ADR-0013 ("Nothing read is ever rendered", `docs/adr/0013-screen-corroboration-of-waiting.md:267-270`)
  and ADR-0030 ("Nothing read off a pane is ever rendered",
  `docs/adr/0030-the-rule-engine-as-an-input-channel.md:147-159`): **for one surface only**, the
  cockpit's preview of the selected agent's pane. The rule engine's reads stay matched and dropped.
- ADR-0024 (the snappy tick): two lanes outside the tick, each on its own thread.
- ADR-0016's cost rule (`docs/adr/0016-the-query-surface.md:297-330`) now also bounds the preview
  and the `gh` lane.
- ADR-0032's "Rejected alternatives: Size, PR and checks — Arc 16" (`docs/adr/0032-read-only-git-facts.md:258`):
  PR and checks arrive here; size stays out (S5).

**Authority**: the operator's intent for Arc 16 (doors "The live preview", "PR and checks over
`gh`", "Where PR and checks show"; non-goals 2 and 3; the boundary tests); the operator's rulings
T6, U3, W2 and W3 (Arc 14); measurements taken on 2026-10-16 with wezterm `20260917` and gh
2.102.0.

Code facts below were read at `4a8219d`.

## Context

The cockpit (ADR-0033) shows everything agentlemancer knows about the selected row. Two things it does
not know yet:

- **What an agent is doing.** Today the only screen read is the rule engine's: plain `get-text`
  through `Mux::read_screen` (`crates/agentlemancer-core/src/ports.rs:1629-1659`,
  `crates/agentlemancer-system/src/wezterm.rs:469-475`, argv `:1433-1441`), only for Claude Code Cards
  in `Busy` or `Unknown`, at most 4 per 1 s tick (`crates/agentlemancer-core/src/screen.rs:64`) on the
  gather worker, inside a 200 ms budget (`crates/agentlemancer/src/gather.rs:1206-1220`). Its text is
  matched and dropped and never rendered (`screen.rs:73-74`; ADR-0013; ADR-0030), and a test pins
  that `gent doctor` prints no byte read off a pane
  (`crates/agentlemancer/tests/doctor_attention.rs:233-236`).
- **Where a worktree's branch stands on GitHub**: its PR and the PR's checks. agentlemancer has never
  reached the network. ADR-0032 forbids fetch, `ls-remote` and any remote call for git.

Measured on 2026-10-16: a plain `get-text` of a busy pane costs 11–15 ms, and a 500 ms
cadence on one pane costs ~2.2 % of one core. Plain output strips every control
character but `\n`, every escape sequence, bidi controls, ZWSP and BOM, and keeps U+2028/U+2029,
ZWJ/ZWNJ, tag characters and unbounded combining runs. `InertText::from_untrusted`
(`crates/agentlemancer-core/src/domain.rs:715-733`) encodes control characters, bidi and `\n` but passes
that residue. One GraphQL call per repository answers PR and per-state check counts for up to 32
branches for 1 rate-limit point in 0.5–0.8 s. `gh`'s exit code is 0, 1 (any failure,
including a partial answer with data on stdout) or 4 (not authenticated), and its own timeout is
60 s. `gh auth status` hits the network and calls an offline token invalid. A branch name
is not unique across forks.

## Decision

### The preview: a monochrome tail of the selected agent's pane

**What is read.** For **the selected agent only** — the Card the list or the Finder selects — one
plain `get-text` of its pane about every **500 ms**, never `--escapes`. It is a new `Mux` method,
`read_preview(&self, pane: &VerifiedPane)`, with its own argv
`cli --no-auto-start get-text --pane-id <N> --start-line 0`. `--start-line 0` names the top of the
visible screen, which is `get-text`'s default range [INFERENCE:
byte-identical output; slice 4's e2e check compares both forms on a quiet pane]. The distinct argv is
deliberate: the engine's read and the preview's read are different value paths with different
contracts, and the port, the fakes, the e2e shim and a trace can all tell them apart. The preview
never displays, and never reuses, the engine's `ScreenObservation`.

**When it is read — measure the gate before any process exists** (ADR-0016 rule 1). The shell asks
for a preview only while **all** of these hold, and tells the lane to stop the moment one fails. It
re-checks them after **every** wake it handles — a tick, a key, any mouse event, a resize, a notice,
an overlay opened or closed by any means — before drawing that frame, from the same geometry it
draws (step0-r4 F-1), so no input path can leave the lane reading a pane whose preview is gone:
- the frame is ≥ 80 columns and a detail pane is drawn: no overlay covers it (the Finder at ≥ 80
  columns draws one, ADR-0033);
- **the detail pane has room for the preview** (step0 F-1): the preview area is what is left after
  the heading, the facts and the actions, and it exists only when at least a header and three rows
  remain. The planner reads that from the **same** frame geometry the frame is drawn from
  (R22), so a wide but short frame, where the pane says "no room for the preview", reads nothing;
- the selection resolves to a Card, in the list or the Finder, whose state is not `Dead` and
  whose `pane` is `Some(VerifiedPane)` this tick (`domain.rs:1106-1109`);
- **that pane was verified recently** (step0-r2 F-1): the shell records the instant it accepted
  each tick, and a preview target carries the acceptance instant of the tick that verified its
  pane (`VerifiedPane`, `domain.rs:836-843`, holds a tick but no time). A selection change, a
  reopened surface or a resize carries that same instant and never refreshes it; only a newly
  accepted tick that verifies the pane does. A pane verified 2.5 s or more ago is not read, so a
  remembered pane id is never read and a stalled gather stops the preview whatever the operator
  does in the UI; the pane then says `preview paused — the list last refreshed <age> ago` and shows
  no rows.

Changing the selection stops reading the old pane: the lane applies every queued command before
each read, so the old target is gone before the next read starts. A read already in flight
completes and its result is discarded by the shell, because it no longer names the selected Card
and pane.

**Bounded twice** (ADR-0016 rule 3; step0 F-5): one pane at a time, never two reads in flight, each
read under the adapter's existing 2 s call bound (`wezterm.rs:71`), and **at least 500 ms between
two read starts, whatever commands arrive**: the deadline belongs to the lane's schedule (a pure
state machine), so neither a new selection nor a tick's renewal can start an extra read.
At most 2 `wezterm cli` processes per second, ~2.2 % of one core while drawn, nothing otherwise.
A flooding pane in the same mux slows every reader; the
preview's own reads are what that contention can delay, never the tick.

**Where it runs.** On a **preview thread** of its own (ADR-0024 amended): never on the UI thread
(the read is a subprocess) and never on the gather worker (a 2 Hz read does not fit a 1 s gather,
and must not compete with its 200 ms screen budget). It holds its own `Box<dyn Mux>` and talks to the
shell over channels, as the gather worker does (`crates/agentlemancer/src/run.rs:430-475`).

**What is shown.**
- The tail: the **last N rows** of the read, where N is the preview area's height; never the
  first N, because a busy pane returns more rows than its viewport. An alternate-screen
  program shows its current screen, which is all `get-text` returns.
- Rows arrive at the agent's width and soft wraps cannot be recovered, so every row is
  **clipped** to the column, with `…` in its last cell when cut, and **never rewrapped**.
- On a failed read, a **fixed agentlemancer label** and nothing else — the previous rows are dropped,
  never shown as current, and WezTerm's stderr (a timestamped log line) is never shown:
  `pane not readable` (the read failed: the pane is gone, or the mux refused), `pane read timed
  out`, `wezterm could not be run`. The label names the pane id, which is agentlemancer's own fact.
  When the preview thread itself is gone, the shell says `preview stopped — restart agentlemancer`
  rather than leaving the last rows on screen.

### The preview's inert boundary

**Every row is its own minted value.** The lane splits the read on `\n` and mints each row with
`InertText::from_untrusted` (ADR-0026 R5: one value cannot author line structure), so no control,
bidi or newline survives in any row.

**The residue gets a stricter display policy, in the preview only.** The rows drawn in the preview
pass one more, preview-only step in `agentlemancer-ui` before they are clipped. It encodes, as the same
visible `<U+XXXX>` placeholder ADR-0026 uses:
- **line and paragraph separators** U+2028, U+2029;
- **joiners and invisible operators** U+200C, U+200D, U+2060–U+2064, U+034F, U+00AD, U+180E;
- **variation selectors** U+FE00–U+FE0F, U+E0100–U+E01EF, and the **emoji skin-tone modifiers**
  U+1F3FB–U+1F3FF;
- **tag characters** U+E0000–U+E007F;
- a **tab** (U+0009), which `get-text` expands to spaces but `from_untrusted` would keep literal;
- every **zero-width character** — ratatui's own cell width for it is 0 — beyond the **second** in
  an unbroken run after a base character (so `e` plus thirty U+0301 shows `é́` and twenty-eight
  placeholders; two stacked marks, enough for Vietnamese, stay as written).

The principle: in a surface whose geometry is the point, any code point that is invisible, or that
can make the terminal disagree with ratatui about how many cells its neighbours take, is shown as
what it is. Emoji joined by ZWJ therefore show as their parts with `<U+200D>` between them. The
preview is monochrome (non-goal 3), so fidelity is secondary to the row staying inside its cells.

**`InertText` itself does not change.** Its other uses (titles, folders, branches, worktree badges,
doctor rows, notices — some sixty call sites across `agentlemancer-core`, `agentlemancer-ui` and
`agentlemancer`) keep today's encoding, so no other surface's output moves in this arc. Those surfaces
can carry the same residue today; the operator ruled that they stay as they are
in this arc, and an ADR-0026 amendment for them is left for a later arc.

**This is the whole amendment of "never rendered".** ADR-0013's and ADR-0030's rule now reads:
*nothing the rule engine reads off a pane is ever rendered; the cockpit's preview renders the
selected agent's own pane, read on its own port method and lane, row by row through the inert
boundary and the preview's display policy.* The engine's `ScreenObservation` never reaches
`agentlemancer-ui`, `gent doctor` still prints no byte read off a pane (`doctor_attention.rs:233-236`
stays as it is), and no preview text reaches a Card, a reason, a log line, the tick trace or
`state.json`. **The proof is behavioural, not a spelling pin** (step0 F-12): a shell test gives the
engine's read and the preview's read two different canaries for the same selected Claude Code
Card and asserts that only the preview canary is drawn, and that neither reaches a Card's reason, a
notice, `state.json` or the trace.

### PR and checks over the user's `gh`

**Read-only GraphQL through `gh`, never the network directly, never a write.** One call per
resolved GitHub push repository: `gh api graphql --hostname github.com -f query=<the fixed query> -f owner=<o> -f
name=<n> -f b0=<branch> …`. The query is a compile-time constant; every foreign value
travels as a `-f` raw-string variable, never `-F` (which reads `@file` arguments) and never on
stdin (`run_with_timeout` offers none, `crates/agentlemancer-system/src/lib.rs:127-128`). A test pins that
no argv this module builds names a subcommand other than `api graphql`, a method flag, `-F`,
`--input`, or a query containing `mutation`. agentlemancer never creates, comments on or re-runs
anything, and never fetches (non-goal 2).

**The query** (counts form): for each branch alias, the newest five
pull requests whose head ref has that name, in any state, on the push repository **and on its
parent** — number, state, isDraft, url, createdAt, mergedAt, the head repository's `nameWithOwner`,
and the last commit's oid and `statusCheckRollup` with its state and per-state counts
(`contexts(first: 0)`); plus `nameWithOwner`, `isFork` and `rateLimit { cost remaining limit
resetAt }`. Up to 32 branches per call; more are chunked.

**Which PR is the branch's.** A PR is matched on the GitHub repository the branch is **pushed
to** plus the branch name, never on the name alone (U3):
- **git names the push destination; agentlemancer does not re-implement git's configuration.** For each
  asked branch, two read-only git calls run **inside that branch's worktree** through ADR-0032's
  guarded builder. The first is `for-each-ref` over `refs/heads/<branch>`, printing `%(refname)`
  and git's `push` and `upstream` fields (the ref, the remote's name and the remote-side ref)
  — git applies `pushRemote`, `pushDefault`, the branch's remote, `push.default`,
  `remote.<r>.push`, includes, conditional includes and the worktree's own `config.worktree`. The
  second is `remote get-url --push --all <remote>`, where git applies `pushurl`, `insteadOf` and
  `pushInsteadOf`. They run immediately before each
  `gh` call they serve, never on their own schedule. Inside the worktree matters: measured, a
  worktree's own `config.worktree` `pushurl` and an `includeIf "onbranch:…"` `pushurl` are seen
  from inside it and not from the main checkout. agentlemancer reads only the row whose `%(refname)` is
  exactly `refs/heads/<branch>` (the argument is a prefix pattern, and a descendant
  `<branch>/child` must never answer for a deleted `<branch>`). From that row it takes two
  things. The first is the **pushed branch on the remote**, the PR's head, which may differ from
  the local name. It is git's `%(push:remoteref)` when a `remote.<r>.push` refspec names it.
  Otherwise it is `%(upstream:remoteref)` when the push goes to the upstream's own remote-tracking
  ref and remote (git refuses a fetch mapping that puts two remote branches on one tracking ref,
  measured). It is never read off a remote-tracking ref's name, which a fetch refspec can remap.
  The second is the **repository**, from the URLs. Measured readings, each Unknown with a fixed
  reason, git's stderr never shown:
  - no exact row → Unknown, "the branch is gone";
  - git names no push destination (under the default `push.default = simple`, a branch with no
    upstream) → **Unknown, "git names no push destination for this branch"**;
  - a destination whose remote-side branch git does not name (a triangular or no-upstream branch
    under `push.default = current`, the commonest being a fork workflow; or a branch pushed under
    another name than its upstream's) → Unknown, "git does not name the branch this pushes to".
    An upstream or a `remote.<r>.push` refspec makes it answerable;
  - URLs naming more than one repository → Unknown, "push URLs name several repositories";
  - a host other than `github.com` → **Unknown, "push remote <r> is not on github.com"** — gh is
    never started for it;
  - a URL outside the three measured forms (`git@github.com:o/r(.git)`, `ssh://…github.com/o/r`,
    `https://github.com/o/r`) → Unknown, "push URL not understood";
  - either call failing (a non-zero exit, a timeout, a gone worktree folder) → Unknown, "git could
    not name the push destination".

  Credentials in URLs are discarded and never displayed. Never `origin` by guess, and no `gh repo
  view` (442 ms over the network, and gh's own remote priority is not the branch's).
- A candidate PR is the branch's only when its `headRefName` is the **pushed** branch and its head
  repository's `nameWithOwner` equals the **push repository's own** `nameWithOwner` as GitHub
  returned it (so a renamed repository or a case difference still matches). A deleted head
  repository (`headRepository: null`) is never a match. A fork's PR under the same branch name is
  therefore never the branch's PR.
- Looking on the parent too is what makes a fork clone honest: a contributor's PR lives on the
  parent, with its head in the fork.
- **A truncated answer proves nothing about what it did not return** (step0 F-3). Each
  `pullRequests` connection (the push repository's, and the parent's when there is one) is kept
  apart with its `totalCount`, its nodes newest first, and whether an error names it. The newest
  matching PR over both is the branch's PR **only if** no needed connection carries an error and
  every truncated connection's oldest returned PR was created strictly before that match (so
  nothing it did not return can be newer). "No PR" needs every needed connection complete.
  Anything else is **Unknown, "more pull requests share this branch name than agentlemancer reads"**
  (or the error's reason) — never "no PR", and never an older PR standing in for a newer one.

**What a branch's answer can be.** `Off` (the lane is turned off), `NotAsked`, `NotApplicable`,
`Unknown(reason)`, or `Known` with its learned instant: "no PR", or the PR — number, state (open,
closed, merged with its date), draft, URL — and its **checks**: `statusCheckRollup: null` is **"no
checks"**, never zero checks; otherwise GitHub's rollup state with the counts grouped as passed,
failed, pending, skipped and (for a bucket this build does not know) "in a state agentlemancer does not
know". A merged PR keeps its rollup, labelled as the last commit's before the merge. The checks
line names the commit they ran on, and says "local tip differs" only when the local tip is known
and is another commit ("local tip Unknown" when it is not known).

**`NotApplicable` only from positive evidence** (step0 F-2): detached only when the listing names
the worktree with no branch (`Location::Detached`, `crates/agentlemancer-core/src/reconcile.rs:4741`),
bare only for a bare hub's own row, a plain folder only for a plain-folder project. A worktree row
whose branch the listing could not establish — a Card-proven row of a project whose listing failed,
a row a stale listing lacks, a row the listing names twice differently — is `NotAsked` or
`Unknown` with the listing's own reason, never "detached" and never "no PR".

**Availability is decided per call, never by a probe.** No `gh auth status` (it hits the network
and calls an offline machine's token invalid). Each call's own outcome is classified into a
closed set, and **gh's stderr is never rendered** (it carries server text); the classification is
the only thing shown:

| outcome | answer for the call's branches |
|---|---|
| spawn fails with `NotFound` | Unknown — `gh` is not installed |
| exit 4 | Unknown — `gh` is not logged in (`gh auth login`) |
| exit 1, stderr names HTTP 401 / bad credentials | Unknown — `gh`'s token was refused |
| exit 1, stderr names a rate limit, or the answer's `remaining` is below the floor | Unknown — GitHub's rate limit is nearly spent; asking again after `<resetAt>` |
| exit 1, stderr names a dial / proxy / DNS / TLS / deadline failure | Unknown — GitHub could not be reached |
| killed at agentlemancer's timeout | Unknown — `gh` did not answer within 10 s |
| exit 1 **with JSON data on stdout** | a **partial answer**: every alias with data is used; an alias named by an error path, or missing, is Unknown — GitHub answered with an error for it (`NOT_FOUND` on the repository: "repository not found on GitHub") |
| exit 0, stdout not the expected shape | Unknown — `gh`'s answer was not understood |
| any other exit | Unknown — `gh` failed (exit N); its message is not shown |

**The lane** (ADR-0024 amended; ADR-0016's rule):
- A **`gh` thread** of its own: a call costs 0.5–1 s and up to the timeout, so it can never run
  on the UI thread or in the gather's tick.
- **The gate first: only while a `PR:` line is drawn** — the detail pane shows a worktree and its
  `PR:` line is among the lines it draws, or the `i` overlay on a worktree shows its `PR:` line. An
  agent or project in the detail pane, a `PR:` line clipped by a short frame, the Finder's Session
  detail (which shows no PR), and a 40-column sidebar with no overlay ask nothing; the where-badge
  stays local-only. With the config key off, **no `gh` process is ever started**, `gent doctor`
  included.
  *Revised 2026-10-17 (ADR-0035, Arc 17 rulings R9 and R14):* the gate is now every visible
  worktree row in every layout — the cells on each row are the PR's — so a 40-column sidebar asks
  for its drawn worktree rows too, and a refresh carries the same project's branches whose answers
  are 30 s or older. The where-badge is gone. With the config key off, still no `gh` process.
- **One call per resolved push repository**: the worktree whose `PR:` line is drawn, its branch
  first, plus the other drawn worktree rows of the same project, each resolved in its own worktree
  and then grouped by the GitHub repository it pushes to (usually one call: one query for the
  visible branches, at no extra point).
- **Bounded twice**: one step in flight at a time, git or `gh`; at least 1 s between two `gh` call
  starts, the due branches' push-destination resolutions running together immediately before
  the call they serve (amended in Arc 16 slice 6's fixes, ruling R23: they are two ~2 ms local git
  calls each, so a 1 s gap between them made a worktree's PR wait one second per drawn row); the
  lane applies the latest ask before each step (a selection moving quickly through
  rows costs at most one call per second, for the row it rests on); each `gh` call killed at
  **10 s** (`gh`'s own is 60 s; GitHub's server gives up at 10 s), its process group with
  it (`run_with_timeout`); at most 32 branches per call.
- **The cache is the anti-starvation mechanism**: an answer per (project, worktree, local branch),
  kept **60 s**, then resolved and asked again while still drawn. **Invalidation travels with the
  ask** (step0 F-4): each asked branch carries its tip fingerprint from the accepted tick — the
  worktree's listed HEAD and the remote-tracking tips ADR-0032's refs lane sampled (as of the last
  push or fetch); an answer is kept with the fingerprint and push destination it was asked under,
  and when an observed part of the fingerprint has changed it is resolved and asked again at once.
  A part the tick could not observe is no evidence of change. When a tick shows a worktree on
  another branch, that worktree's answers for other branches are dropped by the shell on that tick,
  whether or not anything is drawn, and any resolution or answer asked before it is discarded: each
  answer carries the per-worktree branch epoch it was asked under, which every observed switch
  renews, so a switch away and back that ticks saw is never mistaken for no switch. The shell sends a new ask whenever any of this
  changes, even when the drawn branches do not.
- **Accepted bound**: git evaluates `includeIf "onbranch:…"` for the branch checked out when it
  runs. A switch away and back between two ticks while that branch's push destination is being
  resolved, in a worktree whose push configuration depends on the branch, can leave an answer
  naming the other branch's repository until its next refresh (at most 60 s; its age is shown).
- **A failed refresh is Unknown** with its reason, never the last answer re-stamped — the same rule
  ADR-0032's fact lane follows. A `Known` answer is shown with its age. A failed resolution is such
  an answer: the branch reads Unknown with its fixed reason (above, a Known PR included), no `gh` call
  includes it, and it is tried again at its next refresh, like any other answer; its sibling
  worktrees are unaffected, and nothing is borrowed from another worktree.
- **A gone lane is said** (R34, step0-r3 F-1): the shell checks on **every** wake — the 1 s tick
  included — whether either lane's thread has finished, however it ended, so a lane that dies while
  the drawn branches, tips and frame stay the same is noticed anyway, not only when the next send
  fails. Every asked branch then reads Unknown, "the GitHub lane stopped" (and the preview "preview
  stopped — restart agentlemancer"), with one notice per lane; nothing is left on screen as current and
  nothing restarts the lane.
- **Rate limit**: when an answer reports fewer than 100 points remaining, the lane asks nothing
  more until GitHub's own `resetAt`; at the measured 1 point per call and one call a minute while
  a `PR:` line is drawn, an always-open cockpit spends about 60 points an hour of 5 000, plus one
  per push, commit or selection change [INFERENCE: the parent lookups make a call cost more than the
  measured 1 point; the `i` overlay's last line shows every call's `rateLimit` cost and what is
  left, so the desk check reads the real figure].

**The off switch.** A new add-only `config.toml` table, `[github]`, with one key, `pull_requests`
(boolean, default `true`); `pull_requests = false` turns the lane off. A non-boolean value refuses
startup by name, as `portal.animation` does; an unknown key in `[github]` is reported like every
unknown key (`crates/agentlemancer/src/config.rs:773-797`). Named by the operator.

**Where PR and checks show** (W3): the detail pane and the `i` overlay. The sidebar's where-badge
stays local-only.

**Revised 2026-10-17 by `ADR-0035` (Arc 17).** The paragraph above stands as the record of what
Arc 16 shipped. Since `ADR-0035`, every worktree row draws three **cells** (development, review,
merge) from its git facts and its pull request — at every width, the sidebar included — and the
where-badge is retired; the detail pane and `i` give the same cells in words beside the `PR:` and
`checks:` lines.

**`gent doctor`** gains `== GitHub ==`: whether the lane is on (and the key that turns it off),
where `gh` was found and its `gh --version` line (local, no network) or why not, the lane's
cadence and bounds, and the push destination git names for the doctor's own folder's branch (the
two local git calls above). Doctor never queries GitHub: the honest gate is each real call (above), and a doctor that
spent a call would be a second, user-invisible consumer of the rate limit.

**Seam.** `gh` is one adapter with one implementation, so there is no new port trait (YAGNI, with a
seam test: one adapter is a hypothetical seam). The adapter is a concrete type in
`agentlemancer-system` that takes the program to run **and its child environment** (step0 F-6):
production inherits the user's environment, which `gh` needs for its token and proxy; every test
passes an exact environment rooted in its own temporary directory, with no `GH_*` or `GITHUB_*`
credential, so a stand-in can never see the operator's token. Its test seam is a **stand-in
executable**, which tests put in place of `gh`, and which the e2e harness puts
first on every journey's `PATH`. Everything that decides — parsing git's push answer and URLs,
PR matching, applicability, check grouping, the schedule — is pure core code tested with
data.

## Consequences

- The preview costs ~2.2 % of one core while it is drawn and nothing otherwise. A flooding agent
  pane slows its own preview.
- The preview shows at most what the agent's pane shows. An alternate-screen program's scrolled-off
  lines are not reachable; a CR overwrite already resolved into a row is what the pane shows.
- Agent output with emoji or stacked marks reads as placeholders in the preview, never in the pane
  itself.
- agentlemancer now reaches GitHub, through the user's own `gh`, with the user's token and rate limit,
  whenever the cockpit or the `i` overlay draws a worktree's `PR:` line and git names a
  `github.com` push destination for its branch — on by default (W2). A new Blast
  Radius row records it.
- PR and checks are only as fresh as the last call (≤ 60 s while drawn, at once after a push).
- A branch that was pushed somewhere other than where git would push it now reads Unknown or "no
  PR" about git's destination. That is a true statement about that destination.
- Only `github.com`. A GitHub Enterprise push remote reads Unknown ("not on github.com").
  Amended by ADR-0048 (2026-10-26): a host listed in `[github] hosts` is asked like github.com;
  any other still reads Unknown, naming its host.

## Rejected alternatives

- **Sharing the engine's read** (a saving of at most one spawn per second):
  it would put the engine's text one field away from a sink, which is the line ADR-0030 drew.
- **`get-text --escapes`** for colour: it re-emits live sequences, OSC 8 hyperlinks with a
  foreign URL among them. Colour is a later step (T6).
- **A negative `--start-line`** for the tail: it adds scrollback rows.
- **Rewrapping rows** to the column: wrap points are unrecoverable; clipping keeps the rows'
  geometry, which TUIs depend on.
- **Changing `InertText::from_untrusted`** for the preview's residue: it would change every other
  surface's output in an arc whose envelope is the cockpit (ruled by the operator).
- **A cached `gh auth status` gate** (an Arc 14 idea): offline it calls the token invalid and
  would turn the lane off for the session with a false reason.
- **`gh repo view` / `gh pr list`** for repository resolution: network per repository, and gh's
  own remote priority answers "where are PRs filed", not "where was this branch pushed".
- **Reading `git config` and resolving the push destination in agentlemancer**: every precedence rule,
  include and conditional include (`onbranch:`, `gitdir:`, `hasconfig:`) would be a second
  implementation of git's, with its own cache keys to get wrong; git answers the question itself.
- **`git rev-parse --symbolic-full-name <branch>@{push}`**: measured, it exits 128 when the
  remote-tracking ref does not exist locally (a configured upstream never fetched, a branch never
  pushed from here), and its one output cannot be split into remote and branch when a remote's
  name contains `/`. `for-each-ref`'s `%(push)` is the same resolution with the remote's name
  beside it.
- **workmux's node-listing shape and `first: 1`**: twice the points, and `first: 1` by creation
  date attaches a stranger's fork PR to a local `main`.
- **Matching on `headRefName` alone, or on the upstream** (`branch.<b>.merge`): four topocraft-rs
  branches track `origin/main`.
- **A `gh` port trait**: one adapter; the stand-in executable already is the test seam.
- **`gh` calls inside the gather worker**: ADR-0032 kept git there because no fact costs more than
  milliseconds; a `gh` call costs half a second to ten.

## Amendment 2026-10-30 (Arc 20 slice 5, ADR-0052)

**Status**: Accepted. The immersive sheet's preview is the
**Journal**: the same lane, gate, freshness bound, identity filter, no-room rule and display policy,
also read for the narrow `I`'s Journal while its rows are on screen and for the short side A's
Journal at 105–124 columns. **Both modes** speak the header `<Name> · pane <id> · read <age> ago` and
the statuses `blank screen`, `no verified pane` (no pane this tick and Dead), `preview stale · the list
last refreshed <age>`, `preview unavailable · <label>` and `<Name> needs more room` (Q44), where
`<Name>` is `Journal` in the immersive mode and `Preview` in plain; plain's earlier words —
`preview · pane <id> · <age>`, `(blank screen)`, `no preview: Dead`, `no preview: no pane this tick`,
`preview paused — …`, the bare failure label and `no room for the preview` — are replaced by them. No
type is renamed.
