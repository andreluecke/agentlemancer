# ADR-0053: The sheet's polish, the reads an overlay keeps, and an honest gauge

**Status**: Accepted
**Date**: 2026-10-31
**Amends**: ADR-0050 Rule 2 (an overlay no longer narrows the demand); ADR-0052 decision 2 (the bar's
rounding), decision 3 (the demand), decision 4 (the compact sheet's Stats, portrait and overflow words).

## Context

At slice 5's desk the sheet repeated `no git facts: plain folder` on a plain folder's
Quest and cut its own words at 105–124 columns; the five-cell bar rounded up (89 % drew five cells);
the narrow `I`'s 4 × 2 portrait read as a block of colour; and opening `I` dropped every drawn row
from the ledger demand, so half-read files restarted when it closed and the desk's still window
measured those first reads as idle cost. The desk instrument's omp attribution compared a read-only
estate whose model cache could not be opened with writable copies that could. The operator ruled
I28, I30, I32 and I33.

## Decision

1. **The Quest says a sentence once.** A Quest value never repeats one already said: the git value
   adds its uncommitted counts only when they read differently from its lines, and the PR line is left
   out when its words are the git value's (a plain folder).
2. **The sheet's own words are whole.** `+<n> facts · I all facts` (ascii `;`) and `Journal needs more
   room` wrap by words where the pane is narrower, and the layout gives them their rows; the count is
   still the sheet's non-blank lines not drawn. Plain's words, action labels and the Journal's screen
   text keep their rules.
3. **Stats.** Every sheet form shows an unknown Stats value as `?` and says each distinct reason once,
   `? <reason>`, under the facts. A compact sheet at least 80 cells wide draws Stats as two columns of
   aligned label/value pairs (tool calls, input, output, cached, model; the four times) **whatever the
   values' width**: the value columns are bounded by the width left after the labels, and a value wider
   than its column wraps inside it (a word wider than the column — a model identity — broken between
   graphemes), so a long `provider/model` keeps both columns and every fact; narrower than 80, one pair
   per line. The full sheet keeps its labelled lines. Plain is unchanged.
4. **Bars round to the nearest cell** (half up): a five-cell bar is full from 90 % and empty below
   10 % (`<1%` is empty); the number is always beside the cells; unknown draws no cells, `over` its word.
5. **The narrow `I` draws the full 12 × 6 portrait from 80 columns**; below, and in the pane's compact
   forms (105–124, a short height), the 4 × 2 one.
6. **An overlay never changes the list's demand** (ADR-0050 Rule 2): the demand is the open `I`'s
   subject, then the list's selected agent, then — immersive, M — the agent rows the list places
   beneath any overlay, computed as the bare list is. Folded, scrolled-off, `d`-hidden and S rows and
   the plain mode still add nothing. A first read under way continues; nothing re-read on close.
7. **The desk gauge.** The cold window ends after the selected reading is in `I`, `I` has closed, and
   every agent row the cockpit lets the selection reach shows a ledger that is no longer `pending` in
   `I`. The instrument walks the selection from the top edge to the bottom edge — the cockpit's own
   enumeration, never a count of screen rows, which misses an expanded Lineage ancestor and a viewport
   scrolled off its header — and **identifies every row by the subject lines of its own `I`** (the
   `harness: … session <id>` line, `project:` and `path:`; never an age, a state, a ledger, a worktree's
   `folder:` fact or a title), never by comparing the selected line of two screens: rows that read alike
   (one title, one folder, ages at minute granularity) are one line to a screen and fifty to the
   cockpit, and a printed age moves under an unmoved selection. A key is sent together with `I`, which
   the cockpit handles after it, so the overlay is the subject the key left; the same subject as before
   the key is the list's edge, and no timer decides one. The walk visits each agent row with `I`, then
   sweeps back up checking, at the first look, that each is settled and that the rows it meets are the
   walk down reversed; the still window, idle CPU and no-re-read limits judge what follows. omp's and
   opencode's in-process windows run on one writable copy of their folders; the attribution's whole is
   that run; shares are judged against it with the models file's size as the overlap allowance; a
   window lookup that cannot read or parse the model cache fails the measurement by name.

## Rejected alternatives

- **A flat process `rchar` as the settle** (the arc's suggestion) — an idle cockpit reads tens of MB
  per 15 s gathering (measured at the desks of slices 1 and 3), so it never goes flat; a rate threshold or a
  per-thread counter is a proxy the operator's ruling R4 removed.
- **Naming the lane thread for the instrument** — R4 removed it; the observation needs no production
  change.
- **Cutting the overflow words shorter at narrow widths** — the words are the contract.
- **Tabs or a scroll key for Stats** — I32: no new navigation.
- **The full portrait in the pane's compact forms** — they hold 10–29 cells or are short by definition.

## Consequences

- The ledger lane keeps serving a screenful of Cards while `I` or the Finder is open.
- The desk's L3.4 is rerun with the settle; its cold window grows by the drawn rows' first reads.
- A user's read-only omp folder still reads `HP ?` with "catalog … could not be read" — honest; only
  the desk instrument refuses it.
