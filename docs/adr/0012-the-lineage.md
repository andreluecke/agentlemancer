# ADR-0012: One Card per lineage head, proven by record-uuid overlap

**Status**: Accepted; amended 2026-10-09 and 2026-10-18

> 2026-08-12: "Agent Program"/"program" is now the **Harness**, and "Group" is now the **Crypt** (`ADR-0014`, CONTEXT.md). This record's body is left as written.

> 2026-10-18 (Arc 18, `ADR-0037`): the Lineage fold is one **Fold** among three — a project, a
> worktree, a Lineage. `Intent::SetLineageExpanded` and Rule Ln are replaced by
> `Intent::SetFold { fold: Fold::Lineage(head), folded }` and plan's Rule F, which keeps
> `NothingFolded` and `FoldUnchanged` as refusals. It is toggled by `space` on the head's agent row
> or a click on that row's arrow; `l` is retired. An open Lineage is drawn under its head's agent
> row only, never under its attention row in Needs you or Working (design R5). `lineage_expanded`
> keeps its name and polarity, and `lineage: N` its meaning. This record's body is left as
> written.

A Claude Code Session can leave a *trail of Sessions* behind it. Each one is a real, resumable
transcript, each one gets a Card, and only the newest of them is the conversation the user thinks
they are in. agentlemancer therefore shows **one Card per lineage head** and folds the head's **Dead**
ancestors behind it — collapsible, default closed, like a **Group**. The relation is called
**Lineage** and an ancestor that something continues is **Superseded** (CONTEXT.md). Resolution is
pure (`agentlemancer_core::lineage`), derived every tick, and **never persisted**.

Three things decide the shape of this ADR, and all three are measurements rather than
expectations. They came from two read-only probes of a real machine on 2026-08-11 — 12 real Claude
Code transcripts, the largest 12 MB, and a real opencode store — and they are written down here in
full because the next person to touch this will otherwise re-derive them from a plausible-sounding
model and get them wrong. (PRINCIPLES.md "Other programs' internals are re-verified, not
remembered": every fact below is dated, and its expiry is the next time it fails.)

## What the probes established

### Claude Code

1. **Compaction never splits a file.** Four `compact_boundary` records were observed inside one
   12 MB transcript. A plain `--resume` appends in place. Compaction is *not* what creates a second
   file, and a design built on that assumption would fold the wrong things forever.
2. **Fork-with-copy is what creates one** — observed trigger: backgrounding a Session, whose
   children carry `sessionKind:"bg"`. The child transcript **opens with a verbatim copy of the
   parent's live context window**: 513 record uuids shared between one observed pair.
3. **Copied records name the predecessor in a snake_case `session_id` field**, while the camelCase
   `sessionId` is rewritten to the child's own id. `version` and `sessionKind` are rewritten on copy
   too — so they *lie about the original* — and not every copied record carries `session_id` at all
   (`system`, `turn_duration`, and `file-history-*` records do not).
4. **`session_id` has real false positives**, both observed rather than imagined:
   - **the `/clear` trap** — `/clear` opens a new transcript that stamps the **old** id on 31
     records while sharing **zero** record uuids with it. That is a *sibling*, not a continuation.
     A `session_id`-only rule would fold a live, independent Session away.
   - **the injection trap** — a cross-session message injection planted one foreign `session_id` in
     the middle of an otherwise unrelated file.
5. **mtime is useless here.** A real ancestor gained new turns **two days after** it was forked: it
   had been resumed in place. An ancestor can be alive, and can be alive *simultaneously with its
   descendant* — two live processes over one lineage prefix.
6. **There is no index anywhere.** Lineage is derivable only from the files. And old transcripts get
   **reaped**: `~/.claude/history.jsonl` on the probe machine referenced files that are gone. A named
   predecessor with no file is therefore the **normal** case, not an error.
7. **Subagent transcripts** live in `<project>/<session-uuid>/subagents/`, are already never scanned
   (this adapter claims only `projects/*/*.jsonl`), and are **not copied on a fork**. They take no
   part in a lineage.

### opencode

8. **Compaction is strictly in place.** `POST /session/{id}/summarize` returns a bool; the summary is
   an appended message in the same Session, and the `session_context_epoch` watermark row is replaced
   in place. One Session, one id, forever. **opencode has no lineage**, and this ADR gives it none.
9. **But subagent runs are ordinary rows of the `session` table**, marked by an indexed `parent_id`
   column (surfaced as `Session.parentID`, set **only** by the task tool). agentlemancer's query had no
   filter, so the moment a user ran a subagent, agentlemancer would mint a Card for a conversation no
   human can resume. opencode's own picker, `--continue`, and API all filter `parent_id IS NULL`.
10. **Forks are the opposite case and need nothing.** `--fork`, the TUI's fork, and the fork endpoint
    all create independent root Sessions with **no** `parentID` and a `" (fork #N)"` title suffix.
    Two Cards is the right answer, and two Cards is what the absence of a `parent_id` already gives.

## Decision

### The predicate is uuid overlap, and `session_id` is only a candidate generator

> **B continues A** ⟺ B's first uuid-bearing record's uuid **exists in A**, **and** B's last uuid
> **does not exist in A**.

Verified against all 12 real transcripts: it classifies every case correctly, including both traps.

The second clause is load-bearing and not decoration. One real parent had been copied into its child
**in its entirety**, which makes the first clause symmetric — each file's first uuid lives in the
other — and only "B has at least one record A lacks" breaks the tie. Checking that as "B's *last*
uuid is not in A" turns a set-difference over two full parses into a search for two strings.

`session_id` generates candidates and decides nothing (finding 4). `version` and `sessionKind` are
disqualified outright by finding 3: a field a copy rewrites cannot testify about the original.

**A head is a Session nothing continues.** Ancestors are the walk back from a head, one hop at a
time, with a visited set and `MAX_LINEAGE_HOPS`. These are another program's files and they change
under us by design (Hyrum's Law); a truncated or hand-edited transcript could describe a cycle, and
both guards are safe by construction rather than by luck — a cycle contains no head, so it folds
nothing, and a chain past the cap simply stops folding. **The failure mode of this module is *less*
folding, never a hidden Card.**

### Proven or absent, never guessed — and what that costs

Confirming a candidate needs the child's first uuid found *inside* the candidate's file, and that
uuid is copied from the parent's **last compact-window start**: in the real observed pair it sat at
parent lines 232–1041 — squarely in the middle. The head-plus-tail windows the title scan uses would
have **missed the one link this feature exists to find**, so confirmation gets its own read: a single
bounded, streaming **substring** scan of the candidate, capped at `LINEAGE_SCAN_LIMIT_BYTES`
(32 MiB, against a 12 MB largest-observed transcript), chunked with a needle-length overlap so a uuid
straddling a chunk boundary is still found. No parse: a uuid is an opaque 36-character string and
"does this file hold that record" is exactly a string question.

The scan is affordable because of *when* it runs, not how fast it is: **only when a candidate
exists** — rare — and only once per (uuid, candidate contents) pair thereafter (see the cache
section below: the answers are filed under the needle that was searched for, in the bytes it was
searched in).

Every answer the scan could not give is [`Presence::Undetermined`], and `Undetermined` **links
nothing**. A cap that ran out, a file reaped mid-pass, a transcript with no uuid-bearing record: all
of them yield no link rather than a plausible one. Lineage is **proven or absent** (prime directive:
never lie about state — an invented link hides a Card the user can still resume).

Three shapes are refused rather than decided, in the same spirit as **Contested** — agentlemancer does not
pick which of two answers is the user's:

- **Ambiguity**: more than one confirmed predecessor ⇒ no link.
- **Branching**: a Session more than one Session continues is Superseded twice over and folded behind
  **neither**. A Card is 1:1 with a Session and cannot be in two places.
- **A missing ancestor**: recorded as `rooted_here` and the line simply begins there (finding 6).

### One Card per head, with one honesty exception and one deference

The head Card wears a badge counting **exactly the rows folded behind it**, and the fold is the
Group's own interaction grammar (expand/collapse, per-Card, default collapsed, persisted).

An ancestor folds only if it is a Card this tick, is **Dead**, and is in the head's **own Group**:

- **A living Superseded ancestor keeps its own full Card.** Hiding a Session that is running would be
  lying about state, and finding 5 says this is not hypothetical — an ancestor can be alive
  simultaneously with its descendant. It wears the `superseded` badge and folds in on a later tick,
  once it is dead and hiding it costs the user nothing. This is the prime directive outranking
  tidiness, and it is the reason the badge counts folded rows rather than "known ancestors": a badge
  that counted a Card sitting visibly on screen would be describing something it is not hiding.
- **A buried ancestor is neither folded nor counted.** This costs no code at all — a buried Session
  has no Card — and it is recorded as a decision because it is one: Bury is the user's own choice and
  outranks folding. What they put out of sight stays out of sight, is not counted, and is found again
  in the **Finder**, where every buried Session is found.
- **An ancestor in another Group keeps its own row.** A Card never leaves its Group.

**Resurrecting a Superseded Session forks a new line**, and the surface says so before it does it.
That is the user-visible consequence of finding 2, and the reason Superseded had to become a word.

### Nothing about a lineage is persisted

The resolution is derived every tick from files that are re-read every tick. Remembering it would let
a transcript the program has since reaped keep a Card hidden forever — the same reasoning that made
Shadowrealm membership an observation (ADR-0009's addendum). `state.json` gains exactly one
**add-only** key, `lineage_expanded`, and it holds a *user choice* (which folds are open), never a
derived fact. Absent means collapsed, which is both the safe default and what an older agentlemancer
already does with a file that has the key (Reversibility, the same rule `adopted` established).

### The claude adapter may now cache, and why that is not a second source of truth

Lineage needs a whole-file scan; a transcript reaches megabytes. `ClaudeCode` therefore holds a
`TranscriptCache` keyed on each file's **length and mtime**. **An append-only file that has not
changed cannot change its answer** — that is the entire argument, and it is why the old promise
("opens every file fresh, so it can never serve a view of a tree that has since changed") is kept by
the key rather than by re-reading. Anything else — a rewrite, a truncation, a reap-and-recreate at the
same path — moves the stamp and misses. Entries for files a pass did not see are evicted, so the map
cannot outgrow the Catalog (reaping again, finding 6).

The cache lives behind `observe(&self)` and the port signature is **unchanged**: PRINCIPLES.md forbids
interior mutability *at seams*, and this is not at one — the seam still promises exactly what it
promised, and the `Arc` is genuine shared ownership, because the shell **clones** this adapter across
its threads and the clones must not each pay for the same megabyte. It is *not* a process-wide cache
and nothing claims it is: every `ClaudeCode::new` builds its own, so two independently constructed
adapters over one `claude_home` hold two of them. That costs a re-read and nothing else — entries are
keyed on bytes that have not changed, so two caches over one file cannot disagree, only both be right
— and today there is one adapter per process anyway. A poisoned lock degrades to reading the file,
which is slower and identical (No Silent Failures: nothing is fabricated, the work is simply redone).

The key is **what was actually read**, needle by needle: one entry per candidate file at one stamp,
holding each 36-character uuid that has been searched for in those bytes and what was found. Keying
the *verdict* on both files' stamps instead was tried and is wrong twice over — a live successor
appends a new last uuid every second, so every entry would miss on every tick and re-read megabytes
for an answer already held, and a verdict filed under a stamp says nothing about *which* uuid produced
it, which is how a stale entry could answer for a uuid the successor has since replaced. A cache key
must describe what was actually read.

### opencode: filter `parent_id IS NULL` when the column exists

Finding 9, applied. **Optional by contract**, exactly like `time_updated`: a store whose schema does
not carry the column is read with **no filter at all**, which is precisely today's behaviour. A column
that moved must degrade to yesterday's Catalog, never to an empty one (prime directive: do no harm to
the observed). The filter is `IS NULL` rather than a comparison, because SQL's three-valued logic
would make `parent_id != …` drop the very rows we mean to keep.

## Considered options

- **`session_id` alone, no uuid check.** Cheapest, and wrong: the `/clear` trap folds a live sibling
  away and the injection trap links two unrelated conversations. Rejected on the prime directive.
- **First-uuid containment only, without the last-uuid clause.** Fails on the real
  copied-in-its-entirety pair, where the relation becomes symmetric and the code would have to pick a
  direction — which is exactly the guessing this design refuses.
- **mtime, or file creation order, as the direction of the link.** Disqualified by finding 5: a real
  ancestor was resumed two days *after* the fork, so it is newer than its own descendant.
- **Confirming from the existing 64 KiB head+tail windows.** Free, and it would have missed the real
  link (the shared uuid sat mid-file). Rejected: a bound that silently answers "no lineage" for the
  only shape that matters is worse than no feature.
- **A persisted lineage index.** Faster, and it turns a reaped transcript into a permanently hidden
  Card. Rejected — same reasoning as ADR-0009's observation-not-memory ruling.
- **Hiding living Superseded ancestors too**, for a tidier sidebar. Rejected on the prime directive;
  see the honesty exception above.
- **Folding into the Finder instead of the sidebar.** The Finder is the Catalog and shows *everything*
  including buried Sessions; a lineage fold there would contradict what the Finder is for.

## Consequences

- The sidebar stops growing a Card per backgrounded run. The cost is one more thing that can hide a
  Card, which is why every refusal above is a refusal rather than a heuristic.
- `Card` gains `lineage: CardLineage` and `TrackingState` gains `lineage_expanded`; `plan` gains
  `Intent::SetLineageExpanded` with `RefusalReason::NothingFolded` and `RefusalReason::FoldUnchanged`
  (never a silent no-op — Rule C's ruling, applied).
- `ProgramObservation` gains `lineage: Vec<LineageFacts>`, and **empty is a positive claim**: opencode
  reports none because it has none, and nothing downstream may read that as "unknown".
- The lineage is resolved once, over **every** program's facts together (`agentlemancer::gather`), because
  the predicate compares two Sessions and an adapter resolving its own slice would be one program
  deciding a question about the Catalog.
- A user who runs opencode subagents stops seeing Cards for them. This line used to go on "Nothing
  is retroactive: a subagent Session already Raised in `state.json` keeps its entry, and simply
  stops being listed."
  **Amended 2026-10-09 (issue #1).** Leaving the row out of the Catalog was not enough: the plugin
  forwards each subagent's `session.created`/`session.idle` from inside its parent's process and
  pane, so the hook fold minted a candidate for it, Rule L2 found the parent's opencode process on
  that pane and auto-Raised it — and its newer events outclaimed the parent on its own pane. The
  adapter now reports subagent ids positively (`HarnessObservation::non_sessions`), and `reconcile`
  removes them from the hook fold and forgets any tracking already held for them (standing, alias,
  card order, lineage fold). Only a `Read` store's positive classification does that — never
  absence, never while another observation of the same harness is `Unreadable`, never for an id
  another observation lists — and a store without `parent_id` classifies nothing.

## Known gaps, recorded rather than closed

- **A line past `MAX_LINEAGE_HOPS` stops folding.** The Cards beyond the cap keep their own rows and
  their `superseded` badge, which is the failure direction this module always takes.
- **A living middle splits the fold visually.** In `a ← b ← c` with `b` still alive, `c` folds `a`
  behind it (via `b`, which the walk passes through) while `b` itself sits on screen as its own Card,
  between the head and rows that are older than it. The list reads slightly out of order, and that is
  the honesty exception being paid for: `b` is running, so it keeps its row. Recorded rather than
  fixed, because every fix hides a live Session or breaks "a Card never leaves its Group".
- **A lineage whose middle Session is buried** folds the two halves separately: the fold walks links,
  and a buried Session has no Card to link through. Honest, and visibly so.
- **Nothing detects a fork that copied *nothing*** — a fresh Session started in the same folder is a
  fresh Session, and no signal distinguishes it from one. That is the correct answer.
- **The badge counts folded rows, not ancestors.** A head whose only ancestor is alive shows no badge
  at all, because it is hiding nothing. Stated here so nobody "fixes" it into a lie.
