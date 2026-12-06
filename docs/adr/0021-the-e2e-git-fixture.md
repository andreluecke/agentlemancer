# ADR-0021: The e2e git fixture, and J12/J13

**Status**: Accepted

Arc 2 (`docs/adr/0020-archive-the-first-git-write.md`) shipped agentlemancer's first destructive `git`
write without an end-to-end journey: the e2e harness could not mint a Session inside a git
worktree, and the operator accepted that parked dispute and filed this arc. This ADR records the
design **and its finished implementation**:
the `GitFixture`, two `#[ignore]`d journeys (J12, J13), and one fast diagnostic test. No agentlemancer
behaviour changes; every addition lives under `crates/agentlemancer-e2e/`.

**Implemented.** The design below was first landed as a compiling skeleton with every
genuinely new body left `todo!()` (D3's own exception: `spawn_agent_in` carried real,
previously-shipped code, not a stub — see below); all six bodies were then filled. **No `todo!()`
remains** in `git_fixture.rs` or `playground.rs`, and the tree the arc closed on measures
**1946 passed, 0 failed, 71 ignored**, with `fmt`, `clippy --all-targets` and `doc --no-deps` all
at zero warnings, and **all 71 `#[ignore]`d journeys green against real WezTerm** under
`AGENTLEMANCER_E2E_REQUIRE=1` — J12 and J13 among them. Where this document still describes a stub or a
deliberately failing test below, it is narrating **how the design was reached**, not the state of
the tree.

## Decisions

### D1 — The fixture is scaffolding, spelled once, reused by both journeys

`crates/agentlemancer-e2e/src/git_fixture.rs` (`GitFixture`) shells real `git` directly, isolated the
same way `crates/agentlemancer-system/tests/repo_probe.rs` and `.../worktree_remove_adapter.rs`'s own
`Sandbox` already do: an explicit `$HOME` inside the fixture's own tree, global/system git config
pointed at a file that does not exist, `GIT_TERMINAL_PROMPT`/`GIT_DIR`/`GIT_WORK_TREE`
neutralised. It never goes through `agentlemancer-system`, and agentlemancer's own production code learns
nothing new from this arc.

`GitFixture::build(root)` makes one repository (`repo`, one initial commit, on `MAIN_BRANCH =
"main"`) and one linked worktree (`worktree`, on `FIXTURE_BRANCH = "agentlemancer-fixture-branch"`),
and reports every path it made as public fields (A1: "it reports the paths it made"). Both branch
names are fixed constants rather than caller-supplied: nothing in this arc's acceptance criteria
needs more than one fixture shape per journey, and a fixed name is what the survival check (D4
below) can name back without threading it through the test bodies. `build` decides *where* those
two things go by calling `repo_path(root)`/`worktree_path(root)` — themselves `pub`, documented
functions (operator ruling R9) rather than a private layout `build` alone knows, because A1's own
proof test needs to name one of those paths without assuming anything about `build`'s internal
call order (see "A1's guarantee is proven by a public seam" below).

`GitFixture::detach_worktree_head_with_unreferenced_commit` mutates an already-built fixture's
worktree only (`repo`'s own `HEAD` is untouched) — `git checkout --detach HEAD` then one `git
commit --allow-empty`, mirroring `worktree_remove_adapter.rs`'s own
`a_detached_head_with_an_extra_commit_has_a_positive_count`. This is the shape J13 needs (D10 of
`ADR-0020`: a detached `HEAD` reachable from no branch, tag, or remote).

**A1 is an API guarantee, not a filesystem transaction (operator ruling R1/C1).** `build` runs
several `git` calls in sequence and returns on the first failure; there is no rollback of a
partially built directory tree, because a caller that receives `Err` never receives a `GitFixture`
to act on regardless of what is left on disk. The temp root a fixture failed inside is the
journey's own, cleaned up (or left for a human to inspect) exactly like every other failure in
this crate.

**One shared invocation, two interpretations (design review round 1, DR3).** A first draft had
every public method funnel through one `run_git(home, cwd, args) -> Result<()>` helper that turned
any non-zero exit into `Err` — a contract `GitFixture::git_succeeds` cannot also satisfy, since it
must answer `Ok(false)` for that same outcome, never `Err`. `run_git` now returns
`Result<std::process::Output>`, erroring only when `git` could not be started at all; the exit
status is data, not a verdict. Two thin callers interpret that one shared result:
`require_git_success(home, cwd, args)` (strict — bails, naming the invocation and quoting `git`'s
stderr verbatim, on a non-success status) is what `build` and
`detach_worktree_head_with_unreferenced_commit` use for A1's guarantee; `GitFixture::git_succeeds`
(probing) is what the survival checks (D7 below) use. Neither has to duplicate command setup, and
neither can be satisfied by the other's contract by accident.

**A1's guarantee is proven by a public seam, not a private assumption (operator ruling R9, closing
G3, superseding this ADR's own two earlier attempts — R1/DR1's original test and DR5's
`.git`-file-deletion redesign, both wrong for reasons recorded below).**

Two earlier designs were tried and both failed a real constraint, not a style preference:

- **Design round 1 (DR1)** drove failure through a *second* method,
  `detach_worktree_head_with_unreferenced_commit`, after a real, successful `build` — proving that
  method's own failure shape, but nothing about `build` itself. A builder could return a
  half-built `GitFixture` from `build` and this test would stay green, which is exactly what A1
  ("no fixture value is produced at all") forbids.
- **Design round 2 (DR5)** corrected the target to `build` but chose the mechanism of deleting the
  worktree's own `.git` *file* — which still requires calling `build` successfully first, so it
  proves the same wrong method's failure a second time under different framing, and separately
  assumed `git worktree add`'s well-known linked-worktree layout as the thing removed rather than
  forcing `build` itself to fail.
- **Operator ruling R6** first proposed a **read-only root** as the seam and was itself wrong,
  measured: a read-only root yields `exit 1` / `Permission denied` — an EACCES a privileged CI
  process (or `root`) bypasses entirely, and it can also fail during this fixture's own
  filesystem setup (creating `root`) before any `git` invocation runs at all, which is not the
  failure A1 is about.

**R9's seam, adopted:** [`repo_path`](../../crates/agentlemancer-e2e/src/git_fixture.rs) and
`worktree_path` are `pub`, documented functions — the *same* functions `GitFixture::build` itself
calls to decide where the repository and worktree go. The proof test places a **regular file** at
`repo_path(root)` *before calling `build` at all*, then calls `build` directly and asserts `Err`:
no fixture value is ever produced, and the error names the failing invocation (`init` or
`worktree`) and carries `git`'s own stderr. Measured on the design machine: with a regular file
occupying that path, `git -C <file> init` → `exit 128`, `fatal: cannot change to '…': Not a
directory`; `git init <file>` → `exit 128`, `fatal: cannot mkdir …: File exists`; `git -C <file>
worktree add …` → `exit 128`, same fatal — ENOTDIR/EEXIST, never a permission check, so no
privilege level bypasses it and the assertion holds regardless of which spelling `build` runs
first internally.

This resolves DR5's legitimate objection (*do not assume a private path*) the only honest way:
if a test must know a path to force a real failure through the public contract, that path is
part of the contract, not a private detail — `repo_path`/`worktree_path` are now public precisely
so the test and `build`'s own implementation cannot drift apart. The test is
`a_regular_file_at_the_repo_path_makes_build_fail_naming_the_command_and_stderr`
(`git_fixture.rs`'s own `#[cfg(test)] mod tests`).

**Operator rulings R10/R14 (closing G5/G9) describe the tree this arc was seeded from, not this
ADR's own design.** The skeleton this arc started from still carried DR5's superseded
`.git`-file-deletion test — a real, measured `todo!()` panic, but proof of the wrong method's
failure, not A1's own. R10/R14 named that gap and required this document (and the test it
describes) to be brought into line with R9's seam rather than left as though the DR5 design were
still current. The test and this section, above, are that correction: the skeleton's sole failing
test became `a_regular_file_at_the_repo_path_makes_build_fail_naming_the_command_and_stderr`,
which drives `GitFixture::build` itself and failed for the right reason — its own `todo!()` — not
as a superseded artifact. **In the finished tree that test passes**, against a real `build` whose
`git` invocation genuinely fails with git's own `fatal:` diagnostic.

**Operator ruling R18 (screen assertions are wrap-tolerant), applied to J13 by operator
amendment.** R2 had named a 72-character, vocabulary-independent phrase for J13's notices-overlay
assertion without checking it against the playground's geometry. The private mux is fixed at 100
columns and both journeys take `UpOptions::default()`, so that phrase — occupying columns 48..120
of a 159-character body — soft-wraps between `no branch,` and `tag,` and a plain `str::contains`
was **structurally false at every width this playground can produce**. The coder and the critic
each measured this independently and each proposed the same remedy. `git_archive.rs`'s `unwrapped`
helper collapses whitespace runs (newlines included) before matching, so the journey asserts *what
agentlemancer said* rather than *where the terminal broke it*. This is a correction, not a weakening:
the full phrase must still appear contiguously in the collapsed text, and J13 keeps the same
100-column geometry every other journey uses — widening its pane was considered and rejected,
because a journey that passes only at a width no other journey runs at proves less.

`GitFixture::git_succeeds(cwd, args)` is the one additional public method beyond what A1/A4 name
literally: a boolean probe (never an `Err` for a non-zero exit — only for `git` itself failing to
start) that the journeys use for the survival checks D4 requires, sharing the fixture's own
isolation rather than a second, ad hoc `Command` built in the test file.

### D2 — Everything stays inside the journey's own private temp root (operator ruling R15, closing G10)

`GitFixture::build`'s isolated `$HOME` lives under the `root` the caller passes, which both
journeys derive from `Playground::work_dir()` (`<playground root>/work/j12-git`, `.../j13-git`).

**Not literally under `$HOME`** — an earlier draft of the brief said so, and that wording named a
sibling directory the fixtures do not live in. Measured: `Layout::home()` is `<root>/home` while
`Layout::work()` is `<root>/work/<project>` — **siblings** under the playground's own private temp
root, not one nested inside the other. The isolation guarantee this arc actually needs is *the
private temp root itself* (cleared of every ambient `WEZTERM_UNIX_SOCKET`/`HOME`/`XDG_*`/
`AGENTLEMANCER_DATA_DIR`), which `work_dir()` satisfies exactly as well as `home()` would; the seeded
placement (`playground.work_dir()/j12-git` and `/j13-git`) is correct and stands. Nothing this
fixture does can reach the real `~/.gitconfig`, the real WezTerm, the real opencode data, or the
agentlemancer repository itself, whatever environment the test process inherited — the isolation is a
property of `GitFixture` itself, not of being called from a sandboxed process.

### D3 — Seeding a Session in a folder: a delegating sibling (operator ruling R4/C4, C10)

`Playground::spawn_agent`'s existing body hardcoded `let work = self.work_dir();`. The chosen
spelling is a **delegating sibling**: the real work moves to a new public method,
`spawn_agent_in(harness, dead, folder: &Path)`, and `spawn_agent(harness, dead)` becomes
`self.spawn_agent_in(harness, dead, &self.work_dir())` — one line, not `todo!()`, because it is
pure wiring rather than logic this arc needs to design.

This keeps `spawn_agent`'s signature — and therefore its three existing call sites, named by
**stable location, never by line number** (operator ruling R8, closing G2: an earlier draft of
this ADR pinned lines 593/596/696, which this very arc's own edits had already moved by the time
the griller re-checked; a line pin in a document whose own run edits the file it pins invalidates
itself) — **two inside `Playground::furnish`** (its live-agent call and its dead-agent call, both
wanting the default folder) **and one inside `bin/gent-qa.rs`'s own `spawn_agent` free-function
body** — completely untouched: they still compile and behave exactly as before with zero edits
(A2's own requirement), rather than the coder needing to thread a new parameter through call
sites that never want to choose one.

**`spawn_agent_in` carries real, working code, not a stub (design review round 1, DR2).** A first
draft left its whole body `todo!()`, reasoning that no pre-existing test reaches it. Round 1's
review pointed out the actual risk: J12/J13 exercise only `(StubHarness::Claude, dead: false,
<custom folder>)`, so a stub covering the *whole* method — including the Claude-`dead` path and
the entire Opencode path, both used by the three existing callers via `spawn_agent`'s default
folder — would leave those paths reimplemented by the coder with no acceptance test able to catch
a regression in them. The fix is not a new test (nothing in this arc's own three existing callers
is reachable by an automated test even now — `gent-qa` is an interactive tool) but the structurally
safer move: `spawn_agent_in` keeps the crate's previously-shipped, already-correct body verbatim,
with the *one* mechanical substitution this arc licenses — every internal `self.work_dir()`
becomes the `folder` parameter — written by the architect rather than left as a redesign task, on
the same footing as `ADR-0020`'s own precedent for `plan_bury` ("simplified in place rather than
left `todo!()`... a stub there would panic tests this arc did not touch"). The only genuinely new
behaviour `spawn_agent_in` needs from the coder is honoring `folder` instead of `self.work_dir()`
internally — already done, since that substitution *is* the whole diff.

### D4 — Why J12/J13 are built on `Playground`, not `Harness`

Every existing journey (J1–J11) is built on `agentlemancer_e2e::Harness`. J12/J13 are not, and that is
a deliberate departure this ADR records rather than a default followed blindly:

- **A2 needs a real caller.** `Playground::spawn_agent`'s three existing call sites never pass a
  custom folder (D3) — the *only* caller in this whole arc that exercises the folder parameter
  with a real, non-default value is a journey. A Harness-based J12/J13 (which could seed an
  arbitrary folder through `Harness::spawn_pane` alone — already proven possible by J7, which
  needs no change here) would leave A2 an unexercised, untested addition. Building J12/J13 on
  `Playground` is what makes A2 a proven fact rather than a plausible one.
- **`Harness::spawn_pane`'s own arbitrary-`cwd` support (J7's precedent) is real, but orthogonal.**
  It answers "can a journey put a pane's `cwd` anywhere" — already yes, before this arc. It does
  not answer "does `Playground::spawn_agent` — the one method the brief's own fact-check named by
  file and line three times — do the same." Only exercising the named method proves the named
  fact.
- **`Playground` already proved it can drive this exact interaction.** Arc 2's own adversarial QA
  pass drove Bury, the archive offer, the confirm dialog, and the notices overlay successfully
  through `gent-qa` — i.e. through `Playground` — against a live sandboxed agentlemancer (recorded in
  `ADR-0020`'s own verification section). Building J12/J13 on the same tool reuses a path already
  measured to work, rather than re-proving the confirm-dialog and notices-overlay mechanics from
  scratch through `Harness`, which has no equivalent helpers for either.

**The cost of that choice, paid explicitly rather than silently:** `Playground` is deliberately
**not** `Drop`-cleaned (`playground.rs`'s own module doc — it is built to outlive the process that
made it, for `gent-qa up`/`gent-qa down` across separate invocations), unlike `Harness`, which kills
its mux server and deletes its tree in `Drop`. A `#[test]` that panics mid-assertion while holding
a bare `Playground` would leak its mux server and temp tree. `git_archive.rs`'s own `AutoDown` — a
thin `Deref`/`DerefMut` wrapper whose `Drop` calls `Playground::down()` — supplies exactly the
guarantee `Harness` gets for free, scoped to this one test file rather than added to `Playground`
itself (every other `Playground` caller, `gent-qa`, must keep the sandbox alive past this process's
own exit, which is the entire reason `Playground` exists).

`Playground::up_or_skip` is the one addition to `Playground`'s own public surface beyond A1/A2:
`Harness::start_with`'s `Ok(None)`-means-"skip loudly" convention (`REQUIRE_VAR`-overridable),
which `Playground::up` never had because no `#[test]` had ever called it before this arc. Without
it, J12/J13 would either invent their own gate (duplicating `Harness::start_with`'s logic a second
time, badly, by matching on `Playground::up`'s error text) or fail hard on a machine missing a
prerequisite — violating D7 ("skip loudly without `wezterm`/`wezterm-mux-server`/`/bin/zsh` unless
`AGENTLEMANCER_E2E_REQUIRE=1`"), which binds every journey in this crate, not only the ones built on
`Harness`.

**Both of `Harness::start_with`'s gates, not one (design review round 2, DR4).** A first draft of
`up_or_skip` checked only `find_wezterm_dir()`. D7's own text names `/bin/zsh` as one of the three
binaries every journey in this crate skips loudly without, and `Harness::start_with` checks
`agentlemancer_system::login_shell::is_available()` first, before `wezterm`, for exactly that reason —
`up_or_skip` now reproduces both checks, in the same order, with the same `REQUIRE_VAR` handling
for each. This holds even though no code path either journey drives execs through a login shell
today: `Playground` always spawns its stub Sessions with `AgentResolution::OnPath`, directly via
`wezterm cli spawn` (`Playground::spawn_pane`), never through `agentlemancer_system::login_shell`'s own
`zsh -l -i -c "exec …"` wrapper — that wrapper is what agentlemancer's own production Summon/Resurrect
paths run through (`ADR-0010`), and J12/J13 never Summon or Resurrect; they only Bury an
already-live, already-seeded Card. D7's own commitment is not "skip without whatever this
particular journey happens to touch" but "skip without wezterm/wezterm-mux-server/zsh", full stop,
matching what every `Harness`-based journey already does regardless of what each one spawns.

### D5 — The exact text each journey waits on and asserts, taken from the shipped code, not assumed

Read from `crates/agentlemancer-core/src/plan.rs` and confirmed by the operator ruling R2/C2:

- The archive offer's dialog (`ConfirmationReason::ArchiveWorktree::render`): `Delete the worktree
  "{basename}"? Yes / No` — byte-identical in both vocabularies (`ADR-0020`'s D7).
- The D10 refusal's full-tier notice (`ArchiveSafetyRefusal::UnreferencedCommits::full_in`)
  contains the vocabulary-stable substring `HEAD is detached and carries {count} commit(s) no
  branch, tag, or remote holds` in both `Words::Necromancer` and `Words::Plain` — J13's fixture
  produces exactly one unreferenced commit, so the literal substring asserted is `HEAD is detached
  and carries 1 commit(s) no branch, tag, or remote holds`.
- That notice reaches the user through `NoticeScope::Action`'s `detail`, drawn by the notices
  overlay (`draw_notices`, `agentlemancer-ui/src/render.rs`), opened with `!` (`agentlemancer-ui/src/
  input.rs`) — never the compact footer summary, which is a different (shorter) string the ruling
  explicitly says is not the assertion for an opened overlay.
- Bury itself: `b`, unconfirmed (`ADR-0020`, D1/D2). An emptied sidebar reads
  `Phrase::EmptySidebar` in the necromancer column, `no Raised Sessions`
  (`agentlemancer-core/src/lexicon.rs`).

### D6 — Both journeys prove "Buried" independently of the dialog (operator rulings R2/C2, R12/C4)

**J13** waits for the sidebar to read `no Raised Sessions` **first**, and takes its "no dialog
opened" assertion from that **same** captured screen — not a second, later read. A later read
would leave a window in which a dialog could have opened and closed unobserved between the two
reads; reading both facts off one captured frame is what makes "the dialog never opened" a fact
about that frame, not an inference from its absence a moment later. The worktree's continued
existence on disk and the notices overlay are checked afterward, in either order, since neither
can be falsified by anything the other checks.

**J12** waits for the archive dialog's own text to disappear after `y`, then **independently**
waits for the sidebar to read `no Raised Sessions` — before the disk and `git` assertions
(operator ruling R12, closing G7). This is not redundant with the dialog-closing wait: A3 requires
*the Card is Buried*, and a journey that only watched the dialog close would pass even if `y`
removed the worktree from disk without ever persisting the Bury itself (e.g. a `plan_bury` that
ran the archive but failed to write `state.json`). Waiting for the sidebar to independently report
emptiness is what makes "the Card is Buried" a fact this journey actually observed, not one it
assumed from the dialog's own disappearance.

### D7 — Survival checks are `git`'s own answer, not a directory-existence guess (operator ruling R3/C3)

J12 proves the repository survives with `git -C <repo> rev-parse --git-dir` (exit 0), and the
branch survives with `git rev-parse --verify --quiet refs/heads/<branch>` (exit 0) — both through
`GitFixture::git_succeeds`, under the fixture's own isolation, never a bare `Path::exists()` or a
parsed `git branch` listing.

## Confirmed evidence (not re-derived; the operator's own fact-check, re-verified here)

- **The claude stub derives everything from `$PWD`.** Read directly from
  `crates/agentlemancer-e2e/src/lib.rs`: the transcript path is `project=$(printf '%s' "$PWD" | tr
  '/.' '--')`, and both the `session` record's `cwd` and every hook event's `cwd` are `$PWD`. No
  stub change is needed for a Session to be seeded inside a worktree — spawning with a different
  `cwd` is sufficient, confirming what Arc 2's parked dispute had left unconfirmed.
- **`Playground::spawn_agent`'s three call sites**, confirmed by `grep` against this tree and named
  by stable location, not line number (R8, above): two inside `Playground::furnish` (its
  live-agent call and its dead-agent call), one inside `bin/gent-qa.rs`'s own `spawn_agent`
  free-function body. `bin/gent-qa.rs` also declares a *local free function* named `spawn_agent`,
  whose own subcommand dispatch calls it — that pair are textual occurrences of the name, not
  calls to the `Playground` method, and neither is touched by this arc. The count of three is
  counted as method calls, not textual occurrences (an earlier draft of the brief said five,
  conflating the local free function and its dispatch with real callers; corrected by operator
  ruling R4).
- **No pre-existing test is edited or compiler-forced to change.** `spawn_agent`'s signature is
  unchanged (D3); the git fixture, `spawn_agent_in`'s new folder parameter, `git_succeeds`, and
  `up_or_skip` are all additions. `cargo test --workspace --no-fail-fast` at the skeleton stage
  measures **1945 passed, 1 failed** (`git_fixture.rs`'s own
  `a_regular_file_at_the_repo_path_makes_build_fail_naming_the_command_and_stderr`, failing on
  `GitFixture::build`'s own `todo!()` as designed — R9/R10/R14, above and below) **, 71 ignored** —
  the pre-arc 1945-test floor is exactly preserved (zero regressions among them) and the ignored
  count rises by exactly the two journeys added, confirmed by running the gate against this
  skeleton, not assumed. **In the finished tree the same gate measures 1946 passed, 0 failed, 71
  ignored** — the one extra pass being that same diagnostic, now green against a real `build`.
- **The honest negative above was PROVEN by sabotage, not merely asserted** (operator close-out,
  2026-08-24). `spawn_agent`'s delegation was deliberately broken — made to pass
  `work_dir().join("sabotage-not-the-work-dir")` instead of `work_dir()` — and the **entire e2e
  suite stayed green: 71 passed, 0 failed**. Nothing in this repository detects that regression,
  exactly as R11 says. The same pass confirmed the arc's other rules ARE load-bearing: paraphrasing
  `git`'s stderr so the `fatal:` marker is lost fails A1's test (DR8's rule), ignoring a non-zero
  `git` status so `build` returns a half-built fixture fails it (A1's own contract), and changing
  the D10 refusal's wording fails **J13** while leaving J12 correctly green. **A sabotage of
  agentlemancer's own source only reaches the journeys after `cargo build --workspace`** — the journeys
  spawn the built binary, so `cargo test -p agentlemancer-e2e` alone rebuilds the harness and not the
  program under test, and a sabotage that never reaches the system under test proves nothing.

- **A2's honest negative, stated explicitly (operator ruling R11, closing G6).** No automated test
  reaches the default-folder Claude-live, Claude-dead, or `gent-qa` Opencode paths through
  `spawn_agent`/`spawn_agent_in` — measured: among `crates/agentlemancer-e2e/tests/`, only this arc's
  own `git_archive.rs` uses `Playground` at all; every other journey uses `Harness`. This is a
  **pre-existing gap this arc does not open** (those paths were exactly as untested before this
  arc, via `gent-qa`'s own interactive-only reach), and closing it is out of this arc's scope — see
  the brief's own "Out of scope." A2 is satisfied instead by the three bounded obligations R11
  states: (a) structural — `spawn_agent` is a delegating wrapper passing `self.work_dir()` and
  nothing else, checkable by reading; (b) observable — J12/J13 prove the custom-folder path, the
  only genuinely new behaviour; (c) named, not closed — this paragraph.

## Resolving A5 against A1 (design review round 2, DR6)

A5 reads: "`cargo test --workspace --no-fail-fast` still reports 1945 passed / 0 failed and the
ignored count rises by exactly the number of journeys added." Taken as a literal, permanent
equality, this cannot be jointly satisfied with A1 (a failing `git` invocation must be diagnosable
— proven by DR1's own demand for a real test, not merely a doc comment) by *any* design: the
moment any new, passing, non-`#[ignore]`d test exists anywhere in the workspace — which A1's own
falsifiability requires, since a doc-comment promise a builder cannot be shown violating is not
falsifiable — the total passed count is no longer 1945 but 1946. No placement of that test (this
crate, another crate, a doctest) escapes this: `cargo test --workspace` counts all of them, and no
existing test slot (J12, J13) can host it, both because `tests/*.rs` binaries cannot reach
`git_fixture.rs`'s private `require_git_success`/`run_git` (needed to test the failure contract
precisely, per DR5) and because folding it into an already-`#[ignore]`d journey would either dilute
that journey's own single story or itself need to be a third `#[ignore]`d test, which breaks A5's
other clause (ignored rises by exactly two) instead.

**Reading adopted: A5's "1945 passed" is the floor — zero regressions among the pre-existing 1945
— not a ceiling barring new passing tests.** This is the same reading the brief's own charter uses
elsewhere in the identical sentence ("2014 (1945 + 69) is the floor nothing here may lower"), and
the one the brief-review's own gloss states affirmatively: "A5 can fail if either baseline count
**falls**" (griller finding C5, this document's own earlier round) — a count that *rises* does not
fall. Under this reading, the finished state of this arc is expected, and correct, to report
**1946 passed, 71 ignored** — the pre-existing 1945, unregressed, plus the one new fast test A1/DR1
require. A build reporting exactly 1945 with the new test *absent* would fail A1; a build reporting
1945 with the new test present but ignored would fail A1's falsifiability (an `#[ignore]`d test
proves nothing about default `cargo test --workspace` runs) or break the ignored-delta clause
instead. 1946/71 is the only figure consistent with every other acceptance criterion this arc
carries, and later gates in this pipeline should check the pre-existing 1945 for regressions and
the ignored delta for exactly two, not a frozen total.

## Honest negatives

- **No `gent-qa` subcommand for git fixtures.** Named and declined by the brief itself: Arc 2's
  adversarial QA pass built its own repositories with plain shell and drove the whole archive path
  successfully, so the driver surface was never what was blocking anything. `GitFixture` is
  reachable only from Rust (`crates/agentlemancer-e2e/src/**`), not from `gent-qa`'s own CLI. Available
  future work, not this arc's.
- **The branch name is fixed, not caller-chosen.** `FIXTURE_BRANCH`/`MAIN_BRANCH` are constants.
  Nothing in A1–A7 needs more than one fixture shape per journey; a future caller needing a second,
  differently named worktree in the same fixture is unserved by this shape and would need a new
  parameter, not a new method (this ADR's own D3 precedent).
- **`GitFixture` cannot build more than one linked worktree per repository.** J12 and J13 each
  build their own fixture (their own repository, their own single worktree) rather than sharing
  one repository with two worktrees. Simpler, and sufficient for both journeys, at the cost of two
  `git init`s instead of one shared repository — not a bottleneck at two journeys.
- **`AutoDown` lives in the test file, not in `Playground` itself.** `Playground` staying
  non-`Drop`-cleaned is load-bearing for `gent-qa`; a crate-wide `Drop` impl would break the tool
  this whole module exists for. Any future `Playground`-based `#[test]` must supply its own guard
  (or promote `AutoDown` to `crate::playground` if a second caller ever needs it) — not solved
  generically here.
- **`up_or_skip` does not vary its login-shell check by `AgentResolution`.** It always checks
  `agentlemancer_system::login_shell::is_available()` (D4), even though `Playground::up` only ever
  constructs an environment with `AgentResolution::OnPath` — there is no `Playground` equivalent of
  `Harness::start_resolving_agents_through_the_login_shell`, so the check is unconditional rather
  than parametrized. If `Playground` ever grows a login-shell-only mode, `up_or_skip` would not
  need a second gate — the same one already covers it — but nothing today distinguishes the two
  the way `Harness`'s two constructors do.
