# ADR-0031: Projects and worktrees, observed from git

**Status**: Accepted; amended 2026-10-17, 2026-10-18 and 2026-10-21
**Date**: 2026-10-14 (Arc 15)
**Supersedes**: ADR-0019 A1, A2, A3, A5 and A6, and the "derived from Cards" half of A8's
CONTEXT.md entry. ADR-0019's identity rule (R7: a worktree's identity is its toplevel path, carried
as `ChamberId`, never its basename) **stays** and now covers every worktree, the main checkout
included. ADR-0019 A4 (the `worktree/branch` badge never drawn on a sidebar Card) and A7 (no
`chamber:` facet) stay.
**Amends**: ADR-0016 (the Finder can unhide a project) and ADR-0025 (focus records also feed the
go-to-worktree ranking, in memory, armed or not).
**Revised 2026-10-17 by `ADR-0035`** (Arc 17): V1's "every agent of a worktree is a row under it"
now holds for Idle, Unknown and Dead agents only, and the worktree row's where-badge (Arc 15's
term for its right-aligned git facts) is retired, replaced by the three **cells**, `✎`, and from
80 columns ahead/behind and lines. This record's body is left as written.
**Revised 2026-10-18 by `ADR-0037`** (Arc 18): V1 holds again for every agent — each is a row
under its worktree whatever its state, and Needs you and Working list copies. A Chamber is still
observed, never persisted; only its **fold**, the user's view of it, is persisted, as
`state.json`'s add-only `folded_chambers` (worktree paths, sorted, never pruned). A fold never
decides whether a worktree row is drawn (V8). T5's click is select, arm, go: a click on the
selected worktree row arms it, a click on the armed one goes there. This record's body is left as
written.
**Narrowed 2026-10-21** (addendum at the end): V8's holders are the **living** agents only — a
Dead Card no longer keeps a hidden project or glob-hidden worktree drawn.
**Authority**: the operator's intent for Arc 15 (approved 2026-10-13), and the operator's rulings
T2–T5, U2, U4 and V1–V9 (Arc 14).

## Context

Until now a project existed in agentlemancer only as the Crypt its Cards' folders resolved to (Rule G),
and a worktree only as the passive header over a run of Cards (ADR-0019). A worktree nobody works
in was invisible. The order of Crypts and Cards was a persisted creation order the user could
permute (Shift+↑/↓, Rule M).

The operator organises work as projects → worktrees → agents, and the sidebar is to show exactly
that (T2): the agents that need the operator on top, then every worktree of every project, observed
from git, whether or not an agent works in it. This record decides the model and the list. ADR-0032
decides how the git facts behind each worktree row are learned.

## Decision

### Vocabulary

- **Crypt** is a **project**: a git repository (identity: its main working tree's root, the same
  `CryptId` as before), or a plain folder outside any repository (identity: the folder), or `~`, or
  `(no folder)`, as today.
- **Chamber** is a **worktree**: one entry of `git worktree list`, the main checkout included
  (identity: its path, `ChamberId`). A plain-folder project has exactly one Chamber, the folder.
- Both are **observed**, no longer derived from Cards. CONTEXT.md's two entries are rewritten to
  say so; Card = Session stays 1:1.

### Which projects exist

A project is on the list when it is **known** and **not hidden**, or hidden but still holding an
agent (below). The known set:

1. every project a **Raised Card's folder** resolves to this tick (Rule G's existing resolution);
2. every project the operator **added** (`gent project add`, a new `state.json` key);
3. every `state.json` `group_order` entry that resolves to a **git repository root**. `group_order`
   is the existing append-only record of every Crypt that ever had a Card, so a repository does
   not vanish when its last Card is Buried (the operator's ruling). Hiding is the way to remove
   one. Only the field's **membership** is read, never its positions.

A plain-folder project, `~` and `(no folder)` exist only while they hold a Raised Card or were
added: a scratch folder an agent once ran in is not a project forever.

**A project leaves the known set only for an affirmative reason**, never because a probe failed.
A sticky repository whose `rev-parse` fails or times out stays known, with the resolution marked
Unknown. It leaves when its root folder is affirmatively gone (`FolderGone`) and no Raised Card,
add or hide names it, or when it is hidden (then it is hidden, not unknown). Adding an unrelated
project or invalidating a probe cache changes no other project's rows (ADR-0032, "retained
topology").

### Which worktrees get a row

Every entry of the project's `git worktree list`, **except** a path matching a `config.toml`
`[worktrees] hide` glob. The rows of one project are the union of:

- the list's entries (ADR-0032). When a refresh of the list fails, the project's **last
  successful listing** stands, marked stale with the reason. A row leaves only when a later
  successful listing no longer names it, so a sessionless worktree does not vanish on a transient
  git failure;
- the toplevel each of its Raised Cards' folders resolved to this tick (the existing `rev-parse`).
  A worktree created between two probes, or a project whose list never succeeded, still gets the
  rows its Cards prove. When the list has never succeeded, the project header says so (Unknown,
  never "no worktrees");
- the toplevel each **live** candidate Session's folder resolves to, **Buried included** (step0-r9).
  V8 keeps a hidden row while a Buried agent still runs, so that agent's worktree must exist as a
  row even when no listing names it and no Raised Card proves it. The Session gets no Card back:
  Bury stays the user's choice. The worker's provisional reconcile names the live candidates and
  their folders, the gather resolves those folders with the existing resolver, and each resolved
  path is observed like any other row (its hide result, metadata and facts, ADR-0032). No listing
  entry is fabricated.

A listed worktree whose folder is gone keeps its row, marked **gone**. Gone is read from the
filesystem for every listed path (present / gone / Unknown, ADR-0032), never inferred from git's
`prunable` flag alone: a locked worktree whose folder was deleted is listed without it.

A **bare** entry (a bare hub's own repository) is a row too, as U2's "every entry" requires. It is
marked `bare`, has no checked-out branch, and its status and lines facts are NotApplicable. Its
folder exists, so enter on it goes to a place inside it or opens a new tab there, like any row.

**Ownership is decided before visibility.** Which worktree a path belongs to (a Card's folder, a
pane's cwd) is the longest-prefix match over the project's **complete** observed worktree set,
hidden ones included. Hiding only decides what is drawn: a pane inside a hidden nested worktree is
that worktree's place, never its visible parent's.

### Hiding never hides an agent (V8)

- A worktree matching the glob is not drawn and **not probed** (ADR-0032).
- A hidden project (`gent project hide`, the header key) is not drawn.
- While a hidden worktree, or any worktree of a hidden project, holds a **live or un-Buried
  agent**, its row (and its project header) is drawn **marked hidden**. Its Raised agents are rows
  under it as usual. The row goes on the first tick after no such agent is left.
  - **Un-Buried** means a Raised Card, in any state, Dead included.
  - **Live** includes a Session the user **Buried while it still runs**: Rule L's liveness for
    every candidate Session, computed before the tracking filter, counts toward the row. The
    Buried Session gets no Card row back: Bury stays the user's choice. The worktree row stays,
    marked hidden, until that process dies.
- Its agents also appear in Needs you and Working as usual.
- **V8 comes before every eligibility rule.** A hidden plain-folder project whose only remaining
  agent was Buried while live is no longer "known" by the plain-folder rule above (no Raised Card,
  no add), and V8 still draws it, marked hidden, until that agent dies. Hidden identities are
  persisted, so after it goes it stays findable in the Finder (below).

### Where an agent's row goes

A Card's worktree is the worktree whose path **equals** its folder's resolved toplevel (git's own
answer, exact). When the folder's resolution is not a repository answer (`FolderGone`,
`WorktreeLinkBroken`, `Unresolved`), the Card goes under the **listed** worktree whose path is the
longest prefix of its folder, when one exists. That is path containment, an observed fact, never a
guess about repositories. Otherwise it goes under a plain-folder project of its own folder, as
today (ADR-0019 A6's fallback). A gone worktree's Dead Card therefore stays under its worktree
while git still lists it.

Every agent of a worktree is a row under it (V1). Dead ones are drawn dimmed until Buried. Jump,
Call, Bury, Slay, rename, Resurrect and the lineage fold keep working on every agent row.

**Lineage folds stay inside the worktree** (Card = Session). Rule Ln's third fold
condition changes from "same Crypt" to **same worktree**. A Dead ancestor in another worktree of the
same project keeps its own row under its own worktree. The lineage itself, the Superseded badge
and Resurrect's fork warning are unchanged.

### The list (T2, U4, V9)

Top to bottom:

1. **Needs you**: every Waiting Card, then every Done Card.
2. **Working**: every Busy Card.
3. **The projects.** Git projects first, then plain-folder projects, then `~`, then
   `(no folder)`. Within each kind, projects are ordered by title (case-insensitively), then by
   path.
   - Each project is a header, collapsible as today.
   - Under a project come its worktree rows: the main checkout first, then newest first by
     creation time; a worktree with no creation time is last, ordered by path.
   - Under each worktree come its agent rows, ordered by displayed title (case-insensitively),
     then by `CardId`.

Within one section the order is **by state, then oldest change first**. A Card's "change" is the
instant agentlemancer first observed it in its current state. This is shell memory, like ADR-0029's
watermark, and is not persisted. After a restart every Card starts equal, and ties keep tree
order. A Card in a section is also a row under its worktree: the two rows are two views of one
Card, and acting on either acts on the Card.

**Nothing re-sorts on activity except the two sections.** The project and worktree order changes
only when a project or worktree appears or disappears, or when a worktree's creation time is
**first learned**. A row read in the same gather that first draws it already has its btime
(ADR-0032). A row whose btime could not be read sits last until its first successful read. Once
learned, a btime is retained, so a later failed read never moves the row. The agent order under a
worktree changes only when an agent appears, disappears or is renamed. Every order here is a
function of observations, never of a persisted position, so a restart draws the same list once
each row's btime is read again.

### Manual moves are removed; the order fields stay

- Shift+↑/↓, `Intent::MoveCard`, Rule M, `RefusalReason::{AtChamberEdge, AtCryptEdge,
  CardOrderUnavailable}` and `HintKind::{AtChamberEdge, AtCryptEdge}` are deleted. `AtCryptEdge`'s
  only production constructor is Rule M's edge refusal.
- `state.json`'s `group_order` and `card_order` **no longer decide any order**. Old files held
  manual permutations, which are not first-seen order. Both fields remain **readable**, and their
  contents are carried through every load and save. reconcile keeps appending entries for newly
  seen Crypts and Cards, exactly as today, so nothing is fabricated. The one existing removal
  stays exactly as it is: `TrackingState::forget` drops a `card_order` entry for an identity a
  Harness store **positively** classifies as not a Session (`reconcile.rs` ~4223,
  `domain.rs` ~1597-1608). That is how Harnesses are observed, which this record does not change.
  An identity that is merely absent is never forgotten.
  `group_order`'s **membership** (never its positions) is read once more, by Q1's discovery of
  seen repositories (above).
- `collapsed` keeps its meaning: a collapsed project.

### Go to worktree (T5, V7)

A **place** of a worktree is a pane observed this tick whose `cwd` lies inside the worktree's path,
by **longest-prefix match** over the project's complete worktree set (ownership before visibility,
above). A pane inside a nested worktree is that worktree's place, not its parent's, even when the
nested one is hidden. A pane with no `cwd` (ssh, remote domains) is no place. reconcile computes the
places, so the pane a place names is a `VerifiedPane` minted from this tick's observation (a new
`PaneProvenance::Place`). That keeps the minting monopoly in core.

Enter on a worktree row:

- **no place**: open a new tab at the worktree's folder, running the mux's default program;
- **exactly one place**: go there (activate it), or **Call** it when it is parked in the
  Shadowrealm (Rule J: Jump never goes there);
- **two or more**: the **picker**, agentlemancer's own overlay, because activation moves keyboard focus.
  - The places are grouped by window and tab, and the most recently focused one is preselected.
  - A parked place reads `shadowrealm (parked)`, and choosing it is Call.
  - The only create rows are "new tab here" and "in the Portal".

The UI decides 0, 1 or ≥2 from the `Derived` on screen and sends an **explicit** choice: a named
place, a new tab, or the Portal. plan revalidates the choice against this tick and never falls
back silently:
- a worktree that is no longer drawn is refused with `UnknownChamber`;
- a place that is no longer one of its places is refused with `PlaceGone`, naming the worktree and
  the pane (no Card is needed to say so);
- a new tab or a Portal arrival in a worktree whose folder is gone, or not known to exist, is
  refused with `ChamberFolderUnavailable`.

The operator presses enter again and gets the choice the new tick supports.

**Ranking.** The picker ranks places by **recency of observation**, kept in memory and never
persisted. Each observation takes the next value of one in-memory, monotonic sequence counter, and
there are two sources:

- every accepted tick's `list-clients` focus reading (`FocusReading::Known`, ADR-0029's port
  method). It takes its sequence number when the tick is accepted, but **only** when no bridge
  record was delivered after that tick's gather was requested. A level sampled before a newer
  bridge event never outranks it;
- every Lua bridge focus record (ADR-0025), read whether or not a Card is armed. It takes its
  sequence number when it is delivered, in `FeedMark` order.

The bridge record's `at` is informational wall-clock time with one-second precision (ADR-0025,
`agentlemancer-core::bridge`). It is **never** compared, so a clock rollback or two focus changes
within one second cannot reorder places. The picker preselects the place with the highest
sequence number. It says it is in **tab order** only when neither source has observed any of the
worktree's places. ADR-0025's touch authority, arming and rotation rules are unchanged. The
ranking map reads the same records and is not a state source.

Going to a worktree clears no Done by itself. Done clears through its own focus rule when the
operator lands on the pane (ADR-0029), unchanged.

### Projects: add, hide, unhide (T4, V5)

- `gent project add <path>`, `gent project hide <path>` and `gent project unhide <path>` follow `gent
  raise`'s shape:
  1. load the store;
  2. resolve the path to its project: a repository root; or, when the path is not a working tree,
     a **bare hub's root** (below); or the folder itself. A path that does not exist is refused;
  3. plan one intent;
  4. write through `Command::SaveTracking`.

  Each is idempotent: a no-op reports itself and exits 0.
- The hide key on a project header plans the same intent. The `(no folder)` Crypt cannot be
  hidden: its identity is the empty path, which the persisted absolute-path keys cannot spell, so
  the key is refused with `CannotHideNoFolder`, telling the operator to Bury its Sessions instead.
  `~` is an absolute path and hides like any project.
- A hidden project is findable and unhideable in the **Finder**. The Finder lists **every
  persisted hidden identity** (`projects_hidden`) as a row of its own: title (the path's last
  component), path, kind when resolvable or `?` when not, and `hidden`. This list does not depend
  on whether the project is drawn (V8), known this tick or present in the Catalog. A hidden
  project survives the Bury of its last Card, the death of a Buried agent and a restart, and an
  added project that never held a Session is findable too. The rows match the query by title and
  path, below the Session rows. `ctrl-u` on one unhides it. A Session row whose project is hidden
  carries the same `hidden` marker, and `ctrl-u` on it unhides its project. No Card is fabricated
  for a project row.

**Bare hubs are discovered as repositories.** The existing folder resolver answers "not a working
tree" for a bare repository. For a sticky (`group_order`) or added path that answer is followed by
one more read-only call, `rev-parse --is-bare-repository --absolute-git-dir`. When it says bare
and the git dir is the path itself, the path is a bare hub's root: a git project, whose rows come
from `worktree list` run in it, as for any repository. A Session's folder is resolved exactly as
today.

### What this record does not change

The archive offer and its gate (ADR-0020) keep their behaviour and still concern **linked**
worktrees only. Their two consumers of `PlanFacts::chamber_of` (the repopulation refusal at
the confirmed seam, and `chamber_emptied_by_bury`, folded ancestors included) keep that field. It
is now built from this tick's Chamber ownership, restricted to linked Chambers: the main checkout,
which now has a Chamber of its own, is never in the map, so it is never offered for removal. Only
the field's MoveCard use goes. Done, the rule engine, how any Harness is observed, Resurrect, the
Catalog, the Portal and the Shadowrealm are unchanged.

## Consequences

- A project row costs git work even when no agent is in it. ADR-0032 bounds that work.
- ~15 test files pin today's shape. Each test gets an individual disposition; none is deleted in
  bulk.
- A Card appears twice when it is Waiting, Done or Busy. Selection therefore names which of the
  two rows is selected.
- The order inside a section is lost on restart. That is the accepted cost of not adding a
  `state.json` door for it.

## Rejected alternatives

- **Worktree rows only for worktrees with Cards** (today's Chambers): this is the gap the arc
  exists to close.
- **A home tab per worktree** (T5 model D): it writes into WezTerm and goes stale behind agentlemancer's
  back.
- **Second enter cycles through the places** (T5 model B): activation moves keyboard focus, so the
  second enter would be typed into the target pane.
- **A persisted section order**: a new `state.json` door for an order that only matters within one
  run.
- **Keeping manual moves inside the sections**: the sections carry attention order by rule (U4).

## Addendum (2026-10-21, Accepted): only a living agent holds a hidden row — V8 narrowed

Ruled by the operator on 2026-10-21 ("only a living agent holds it"), after `h` on a project
header left the project on the list: its only agent was a Raised Card whose process had ended.

**Why.** V8 counted an **un-Buried** agent, "a Raised Card, in any state, Dead included", as
holding a hidden row. A project whose agents had all ended therefore never left the list when it
was hidden; the hide was saved, the header said `hidden`, and removing the project took a Bury of
every Dead Card first. Hiding is the operator saying "out of sight"; a Dead agent is not working
and needs no one, so nothing on the list is owed to it.

**The rule.** A hidden project, and a worktree a `[worktrees] hide` glob matches, is drawn only
while a **living** agent is in it: a Raised Card that is not Dead (Busy, Waiting, Done, Idle or
Unknown — Unknown is alive, never guessed Dead), or a live candidate Session the user Buried while
it still runs. A Dead Card holds nothing: it leaves the list with its hidden row. It stays Raised
and is found in the Finder, its project marked `hidden`; `ctrl-u` unhides the project and
Resurrect brings the Session back, after which it holds the row again. A Dead Card in a row that
something else draws — a living agent beside it, or a row that is not hidden — is drawn as before.
"Hiding never hides an agent" now reads "hiding never hides a living agent". No `state.json` key,
config key or wire format changes.

**As built.** `place_in_crypts`' occupancy (`crates/agentlemancer-core/src/reconcile.rs`) counts Raised
Cards whose state is not Dead, plus every live candidate Session; the gather's metadata and fact
eligibility follow this gather's provisional draw, so a hidden row a Dead Card used to hold is
neither read nor asked about. Regression:
`crates/agentlemancer-core/tests/crypts_and_chambers.rs`
`a_dead_agent_holds_no_hidden_project_or_glob_hidden_worktree`.
