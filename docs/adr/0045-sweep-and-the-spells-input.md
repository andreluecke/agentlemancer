# ADR-0045: Sweep (`R`) in the list, and the Spell's input (`# agentlemancer: input`, `$AGENTLEMANCER_INPUT`)

**Status**: Accepted; amended 2026-11-08, 2026-11-11 and 2026-11-12
**Date**: 2026-10-23 (Arc 19, slice 4)
**Amends**:
- ADR-0043 (remove a worktree and its merged branch): its one removal sequence now also runs per
  row of a sweep; `removal::carry_out` is split into its three steps (remove, Bury, branch) so the
  sweep runs them off the UI thread without a second sequence. `D`'s and `gent worktree remove`'s
  bytes are unchanged.
- ADR-0023 (the Spell runs): its negative "no metadata" — a Spell may now carry one header line,
  `# agentlemancer: input "<label>"`, the first metadata agentlemancer reads from a Spell (L18); and the
  Spell environment gains `AGENTLEMANCER_INPUT`, always removed from what agentlemancer inherits and set only
  from the Spellbook's field.
- ADR-0024 (nothing blocks the tick or the input loop): beside the gather worker, the two lanes and
  the creation thread, a sweep's survey and its rows' git work run on threads of their own; every
  decision and the one `state.json` write stay on the UI thread.
- ADR-0044: gate 5′'s class gains gate 5″ — no cockpit removal or creation is decided while this
  cockpit sweeps, and no sweep starts while it creates.

**Authority**: the operator's rulings L5, L8, L12, L18, L19, L20, L21, L22 and L24 of 2026-10-21.

## Context

After slices 1–3 a worktree can be created and removed one at a time. At home every Session starts
from main and the agents create the worktrees, so after a round of merges several worktrees and
their merged local branches are left behind; removing them is one `D` each. At work the
operator's ticket Spell needs one typed line — the ticket — and Spells take no input (ADR-0023's
"no metadata").

## Decision

### Sweep: `R` on a repository's header (L20, L24, L5)

`R` on a repository project's header puts that project's worktree rows into **sweep, in the list
itself** — no overlay. Each row's facts are read off the UI thread (`observe_removal`, the same
guarded local reads `D` makes; nothing is fetched) and Rule Rw — `D`'s own gates — is asked as `D`
asks it: where `D` would open its dialog the row gets a box, pre-checked exactly where `D` would
pre-check the branch (proven merged: landed blobs, merged into the base with its own work, or the
PR merged at the branch's own head, L8); every other candidate's box is unchecked, its second line
saying why (`PR #13 is closed without merging — branch closed is kept`, `its upstream
origin/pruned is gone (as of the last fetch) — branch pruned is kept`, `not proven merged: it has
no commits of its own — branch fresh is kept`, L5). The main checkout, a bare hub's own entry, a
worktree with uncommitted changes (the `✎` rule), one whose changes are not known yet, and every
row Rule Rw refuses (a living agent — `an agent is still working in it — Slay it first`, a nested
worktree, an unresolvable scope, a detached HEAD with unreferenced commits, …) get **no box**, the
reason on the row's second line when it is selected and in full when `space` is pressed on it.

`space` or a click toggles a box; `esc` leaves the sweep with nothing written; `enter` asks **one**
Yes/No, default No: `Delete 3 worktrees of "agentlemancer"? Yes / No`, `branches that go: shipped,
fix-1`, `branches kept: wip`, the panes that stay open and the Dead Cards Buried with them. The
question and the notices list scroll (`j`/`k`, `PageDown`/`PageUp`, `Home`/`End`), so a batch of a
hundred rows is readable to its last branch. `R` on a **folded** repository header shows its rows
for the sweep only — no fold is written; `esc` in the list and the Yes fold it again, while `No`
returns to the sweep, still revealed. `R` anywhere else —
another row, a plain folder, `~`, `(no folder)` — says why and does nothing.

### Each row removed as `D` removes it (L8, L19, L21, L22, ADR-0043)

On Yes the rows go **one at a time, in the list's order**. At its turn each row's facts are read
again and Rule Rw decides it again with the survey's branch choice as the dialog's answer — a
living agent that started since refuses it, a tip that moved keeps its branch — then slice 2's
steps run: `git worktree remove` (never `-f`; git's refusal verbatim and read back), only when the
world shows the worktree gone the Bury of its Dead Raised Cards, then `git branch -D` only for a
branch proven merged at its turn and only after the proof's inputs re-read unchanged. Open panes in
it stay open. A refusal or failure on one row is that row's outcome and the next row goes on. The
footer says `swept agentlemancer: 2 of 3 worktrees removed — ! for details`, clean or not; `!` opens the
notices list, whose **last sweep** section holds every row's lines as the re-observation found
them (the outcome rule) for every sweep, clean or not, kept in memory for the cockpit's life; a
sweep with a row that is not clean also raises one `Degraded` notice. The undo slot is cleared when
the sweep starts (L21).

### Off the UI thread, decided on it (ADR-0024)

The survey and each row's git work — the facts, the removal, the branch — run on a thread of their
own (one job at a time); Rule Rw, the Bury and the tracking write stay on the UI thread, and a
row's Bury is applied to the tracking of that moment, so a Bury, Raise or fold made during the
sweep is kept. The cockpit answers keys while a sweep runs. While it runs, `D`, ADR-0020's offer
and `n` refuse (gate 5″, beside slice 3's 5′), and `R` refuses while a creation runs.

A job that cannot be started is handled by its stage: before any write the row is reported not
started (nothing was written); after the removal and its Bury the row is reported with the
worktree removed, the Bury as made and the branch **not deleted and unknown** — never "nothing was
removed". A job that ends without an answer is reported as unknown, and no row can hold the gate
past the sweep's end. The footer's count keeps each worktree's own outcome: a row whose removal is
known counts as removed whatever its branch step did, and a row whose removal itself ended without
an answer is counted as neither, the footer then adding `, N not known to be removed`.

### The Spell's input (L12, L18) — a new one-way door

A Spell whose file carries, in its first 16 lines and 4096 bytes, exactly one line

```
# agentlemancer: input "<label>"
```

at column 0 — one space after the colon, the word `input`, one space, a label of 1–64 characters
in double quotes with no `"` inside and no escapes, optionally followed by blanks — makes the
Spellbook prompt with that label in a one-line field before casting. `enter` casts it with the
typed line (1–1024 characters; an empty line does not cast) in `$AGENTLEMANCER_INPUT`; `esc` goes back
to the list and casts nothing. A Spell without such a line casts in one key as today. agentlemancer
reads the header without executing the Spell, at discovery and again at the cast's gate (a header
that changed since the list was drawn refuses with the existing "changed before it could start").
Two header lines, a header that is not UTF-8 or cannot be read, an empty or over-long label, a
header the 4096-byte window cuts off (a line that begins `# agentlemancer:` or a prefix of it and is not
complete inside the window — whether it wants input is unknown), or any other text after
`# agentlemancer:` is a **diagnostic**: the Spell's row reads `! <name>  [bad header]`,
`enter` shows why, `gent doctor` prints it, and nothing is cast — never a guess. The label and the
typed line are foreign text, drawn only inert. The Spellbook's row says `[input: <label>]` and
`gent doctor` says `castable, takes input "<label>"`.

`AGENTLEMANCER_INPUT` joins the names a Spell's environment always has removed (ADR-0023's closed set,
now eight): an `AGENTLEMANCER_INPUT` in agentlemancer's own environment never reaches a Spell.

This spelling and the variable's name are public: the operator's Spells spell them. Add-only: a
new key is a new word after `# agentlemancer:`, never a new meaning of `input`.

## Rejected alternatives

- **An overlay listing the candidates** (workmux's sweep): L24 rules the list itself.
- **Pre-checking from the tick's cells alone**: the cells carry no own-work fact; L5's "no commits
  of its own" is read from the reflog, which only `observe_removal` reads. The survey reads it.
- **A sweep gate of its own** beside Rule Rw: a second gate set would drift from `D`'s; the survey
  and each row's turn ask Rule Rw itself.
- **Deciding every row at the Yes**: facts age while earlier rows are removed; each row is decided
  at its turn.
- **The Bury on the sweep's thread** (`carry_out` whole off the UI thread): `state.json` would then
  have two writers, and a row's Bury planned against older tracking would overwrite a choice the
  operator made during the sweep.
- **A branch box per row**: L24 gives the row one box; its branch follows its proof (L8). `D` keeps
  L19's box for the rare "remove but keep a proven branch".
- **Removing rows concurrently**: one worktree write at a time is what every gate assumes.
- **A looser header** (anywhere in the file, `#agentlemancer`, escapes, `input=`): every loosening is a
  spelling a later format must keep honouring; the strict form can be loosened add-only.
- **Reading the header by running the Spell** (`--agentlemancer-header`): a Spell is the user's code and
  is never run to be listed.

## Consequences

- New core: `crate::sweep` (`SweepVerdict`, `SweepCandidate`, `SweepHold`, `SweepMark`,
  `SweepNote`, `survey_verdict`, `sweep_hold`, `changes`, `sweep_row`, the question's words);
  `Intent::Sweep`, `SweepPick`, `SweepAnswer`, `ConfirmationReason::Sweep`, `Command::StartSweep`,
  `RefusalReason::SweepNothingChecked`, Rule Sw, `plan_removal_row`; `RemovalFacts::sweeping`,
  `RemovalRefusal::SweepRunning`, gate 5″; `WorktreeRemoval::bury_into`. In `spell`:
  `SpellHeader`, `SpellLabel`, `HeaderReading`, `HeaderProblem`, `read_header`, `SpellInput`,
  `InputProblem`, `SpellRefusal::BadHeader`, `SpellEntry::header`; `classify_entry` and
  `revalidate` take the header; `environment` takes the input; `CONTEXT_NAMES` holds
  `AGENTLEMANCER_INPUT`.
- New UI: `UiState`'s sweep (`SweepList`, `SweepEntry`), `KeyOutcome::SurveySweep`, the sweep's
  keys, click, rows and footer; `SpellbookMode::Input`; `SpellbookAction::Cast { spell, input }`;
  their lexicon phrases. The `?` table names `R`.
  The notices list and every confirmation scroll (`UiState`'s overlay scroll, `page_scroll_limit`);
  `UiState`'s retained `SweepReport`; a folded project drawn open for a sweep (`view::rows_open`'s
  `open`; `view::rows` keeps its two arguments). A swept row whose change facts the fact lane has
  not read yet draws `[?]` (reading), never a blank box; only a failed read is a box-less row.
- New binary: `crate::sweep` (`SweepRunner`, `GitSweepRunner`, the seat, `Wake::Swept`);
  `removal`'s `remove_step`, `not_reached`, `bury_step_with`, `branch_step`.
- New system: discovery reads at most 4096 bytes of each executable Spell (`read_head`).
- Residual: `q` during a sweep quits as always; the row in flight finishes or not unreported, its
  Bury is not made, later rows are not attempted. Nothing is killed.
- Not changed: no config key, state, event-file, data-dir or hook-contract change; no dependency;
  no git write beyond slice 2's; nothing fetched, pushed or merged; no pane closed.

## Addendum 2026-11-08 — Arc 21 slice 1

Unchanged by ADR-0055: a sweep row is removed plainly and never forced; "no box for uncommitted
changes" stands. `P` (ADR-0056) is a separate action on the same header — it prunes registrations,
it never removes a worktree — and a prune refuses while a sweep of the repository is in flight.

## Note 2026-11-11 — Arc 22 slice 1 (proposed with ADR-0057)

The `# agentlemancer: input "<label>"` header is unchanged and read only for executable Spells. A Spell
file (ADR-0057) declares several inputs in TOML instead — text or choices, asked in order in a one-line
field or a picker under the Spellbook's retained list — and its Answers reach a `run` step as
`AGENTLEMANCER_INPUT_<ID>`, never as `AGENTLEMANCER_INPUT`, which stays the header's alone.

## Note 2026-11-12 — Arc 22 slice 3

The header is unchanged. A digit never casts an executable Spell, so the header's field is reached from `S` only, and
a digit typed into it is text. A Spell file cast by its digit asks its declared Inputs in S1's field and picker —
the distinction is the file's kind, never the key that cast it.
