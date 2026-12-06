# ADR-0030: The rule engine as an input channel

**Status**: Accepted
**Date**: 2026-10-12 (Arc 14)

## Context

Since ADR-0013, agentlemancer had one non-hook input that could change a state: a pane's own text,
matched against a hand-written three-anchor permission-dialog signature, licensed to cause exactly
one transition (`Unknown` ⇒ `Waiting`, reason `screen`). Arc 14 measured a second thing a pane knows
that no hook says: Claude Code's `✳ ` title means its turn is over (Arc 14's spike measured it —
the glyph lands within 0.2 s of the turn ending and is what a dialog leaves standing), and it stays
standing when the hook that should have said so was never delivered, so a Card can sit `Busy` for
minutes over a finished turn.

Two ways to act on that. One: keep hand-writing matchers, one `StateReason` per new fact, and
re-decide the authority question every time a new glyph appears. Two: adopt the shape herdr had
already built and measured — a **rule file**, rules matched over a pane's title and visible text,
each rule saying which of four outcomes it picks (`working`, `idle`, `blocked`, or `unknown`: a
recognized screen that says nothing about state) — and decide the authority **once**, for every
rule the file may ever hold. This record is that decision.

The authority question is the hard part, and it is a *hazard* question, not a design taste. Until
now a pane surface could corroborate a silence or lift `Unknown`; from here a program's title can
**end a state a hook reported**. Getting that wrong means agentlemancer draws `Idle` for an agent that is
mid-turn, or `Waiting` for one that finished, and the prime directive is *never lie about state*.

## Decision

### Two modules, one file, and where each lives

The **values** are `agentlemancer-core/src/rules.rs`: `Rule`, `Gate`, `Matcher`, `Region`,
`RuleOutcome`, `Channel`, `Visibility`, `RuleSet`, `RuleIndex`, `RuleMatch`, `RuleRefusal`, and the
bounds herdr measured (`MAX_RULES` 128, `MAX_GATE_DEPTH` 8, `MAX_GATES` 512, `MAX_MATCHERS` 1024,
`MAX_MATCHERS_PER_GATE` 32, `MAX_MATCHER_CHARS` 512). `agentlemancer-core` depends on `thiserror` alone,
so this module holds **no parser** and no borrowed pane text outlives a call.

The **format** is `crates/agentlemancer/src/rules.rs` — the shell's business, like every other file the
shell reads — which parses the compiled-in `crates/agentlemancer/src/rules/claude.toml` into those values
and hands `reconcile` one borrowed `RuleSet` as a parameter, not a per-tick input. It is `include_str!`:
nothing edits a rule file at runtime and **no user-editable rule path exists** (YAGNI, With a Seam
Test — the seam exists, the knob does not).

A manifest is **refused whole**, never partly: an unknown field, region or matcher, a `regex`, a
broken limit, or malformed TOML yields `RuleSet::refused(refusal)`, and a refused set contributes no
claim for any Card while `gent doctor`'s `== Engine ==` names the refusal. Half a rule set would be a
classification nobody reviewed (Fail at Install Time, Parse, Don't Validate).

### The file is a herdr rewrite, under Apache-2.0

`crates/agentlemancer/src/rules/claude.toml` is modified from herdr's `src/detect/manifests/claude.toml`
(herdr, Apache-2.0, commit `a124eed7`), attribution kept in the file's own header and in `NOTICE`.
It is a **rewrite, not a copy**: the arc's dependency freeze ships no `regex`, so every `regex` and
`line_regex` matcher is rewritten into the shipped literal subset (`contains`, `starts_with`,
`line_contains`, `line_starts_with`, `line_ends_with`, `line_equals`, `title_class_prefix`), the
fidelity each rewrite costs is named in the file and in the per-rule table of
`docs/acceptance/attention.feature` (criterion 13), and one rule — herdr's `osc_progress_idle` — is
dropped whole because its `osc_progress` region has no `wezterm cli` source at all. Rule ids,
priorities, regions, `visible_*` flags and file order are herdr's,
kept so a classification can be compared against what herdr measured; **a tie goes to the earlier
file order and a later rule replaces it only on a strictly greater priority**.

**Claude Code is the only harness with a file** (ruling A6). `screen::probed_by_rules` is the same
gate on the probe side, so no `wezterm cli get-text` is ever spawned for a pane no rule reads —
shipping a matcher for a harness nobody photographed is the guess the prime directive forbids.
opencode reports through its own plugin (ADR-0011) and omp through its title grammar (ADR-0028).

### One pick per Card, and it is not a text

`RuleSet::evaluate` reads one Card's **own pane surface** — this tick's title for the pane Rule V
verified, plus, when this tick read it and it is no older than `SCREEN_VALIDITY_MILLIS`, that pane's
own text — and returns at most one `RuleMatch`: a stable `RuleIndex`, a `RuleOutcome`
(`Working`/`Idle`/`Blocked`/`Unknown`), a `Channel` (`Title`/`Screen`), and the winning rule's
`skip_state_update` flag. That is the whole report. An `Unknown` pick, and any `skip_state_update`
pick (a flag valid on `unknown` rules only), opens no door below: herdr's "this screen
says nothing about state" changes nothing here either. The index resolves back through
`RuleSet::rule` for anything that needs the id, so **no value this engine produces can carry a
pane's bytes** (ADR-0013, ADR-0026).

**A match that does not happen is not evidence.** herdr's
`default_known_agent_idle_fallback` is refused (ruling A5): an unmatched surface changes nothing, and
an `Unknown` stays `Unknown`. Positive recognition only, with no negative arm anywhere in the engine,
is the same one failure direction ADR-0013 chose — a reworded screen stops corroborating, and the
worst answer the channel can give is the one it gave before it existed.

### No new standing: one corroborating claim and two bounded transforms

**ADR-0006's two rungs and its resolver are unchanged by this arc** — the operator ruled down the
third `ClaimStanding` ("Corrective") that an earlier design asked for, because a standing is a
*general* power and this arc grants only *named* ones (Hyrum's Law: every general power a resolver
learns to hand out becomes someone's expectation). So:

- **`Working`** is an ordinary `Corroborating` claim over `Busy` (`EvidenceSource::PaneSurface`). It
  decides a state only where no `Reported` claim survives, and it may never contradict a report or
  settle a tie — `SourcesDisagree` is declined rather than answered with a weaker third source.
- **`Blocked`** is ADR-0013's Rule Sc re-voiced, on the same gates: an eligible `Unknown` with a
  verified pane, a reading of *that* pane this tick, no live disagreement, and a `blocked` pick on
  the **screen** channel becomes `Waiting` with `StateReason::ScreenCorroborated` — the existing
  screen-corroboration arm, and the same reason label an operator has always been able to check by
  walking to the pane.
- **`Idle`** is the one new power, and it is one sentence: a `Busy` the hooks **reported**, whose
  newest event of any kind — selected by greatest `DeliveryIndex`, aged by its own `last_seen_at` —
  is at least `TITLE_STALE_BUSY_MILLIS` (30 000 ms) old, whose pane was read this tick (a fresh
  screen), for which the engine's pick over title and screen together is `idle` **and** its pick
  over the title alone is `idle`, and whose pane still carries a live Claude process (Rule P's
  attributed process on the verified pane), reads
  `Idle` with `StateReason::TitleEndsStaleBusy`. The screen need not match an idle rule itself — a
  `✳` title over a screen no rule recognizes is enough — but a screen rule that outranks the title
  with any other pick (a live turn, a dialog, the transcript viewer) declines it, and a title that
  does not say idle declines it whatever the screen says. A future stamp is never stale. **Never
  `Done`**: a turn that ended without ever saying so is the Ctrl+C the operator was standing at
  (ADR-0029's gate 1).

The 30 s is a **reasoned correction window, not a measured delivery bound** — the spike's only
longer idle-title interval was a permission dialog, which bounds nothing about hook latency — and it
is a working assumption named as such rather than a fact.

Everything the channel may not do is structural, not promised: it grants no liveness and mints no
pane (a Card with no verified pane is never asked, and `Dead` is never reconsidered); a title that
outlived its program testifies to nothing, because the two doors a title can open (`Working`,
`Idle`) also require a live process on that pane and `Blocked` acts on the screen channel only
(Arc 14's spike measured the `✳`/spinner a `claude` leaves on a pane now holding a
shell); and a pane Rule V found **contested** contributes no claim and no transform to either Card,
because the contested drop is applied before any surface is evaluated.

### Two passes, in this order and no other

Deciding which panes are worth a `get-text` needs this tick's derived truth, so the shell reconciles
twice (ADR-0013's shape, extended). The pass a claim arrives in is part of the ruling, because the
first pass's answer decides whether a screen is ever read:

| | first pass | second pass |
|---|---|---|
| input | this tick's title | title + a screen read this tick, within `SCREEN_VALIDITY_MILLIS` |
| `Working` | may corroborate `Busy` | same |
| `Idle` | **never applies** | may end the stale reported `Busy` above |
| `Blocked` | never applies — its own gate is a fresh reading of *that* pane, and the screenless pass may corroborate a `Working` pick and nothing else | lifts the eligible `Unknown` |
| a stale screen | — | excluded **before** evaluation |
| a declined or failed probe | — | keeps the first pass's state |

A stale-Busy Card must **stay `Busy` through the first pass**, because `Busy` is what keeps it
probe-eligible (`screen::plan_probes`' cap and rotation): ending it on the title alone would drop it from the
probe plan and a higher-priority `blocked` rule on that screen would never be read — the
"permission dialog with an idle title must never read `Idle`" boundary would fail every time the
Waiting hook was missing. `Rule D` outranks the whole channel, and no engine outcome creates `Done`.

### Nothing read off a pane is ever rendered

Non-goal 5 and ADR-0026 in their sharpest form: this is not even a file, it is a live terminal's
cell contents, arriving from another program into our process and then into a terminal the operator
is looking at. The engine matches it and drops it. Every report is a fixed label: the Card carries
`screen` or the `TitleEndsStaleBusy` prose, and `== Engine ==` (which replaced ADR-0013's
`== Screen ==`) answers both *which panes were read and why not* — cap, budget and every decline
reason — and *which rule id this build's engine picked* over each pane read, resolved from the index
through the manifest so the row can name the rule while the text it matched cannot. The pick is
printed as candidate evidence beside the state the Card actually reconciled to and whether Rule Tl
applied it, never as the Card's state. No screen text, no title text, no matcher literal's match
reaches a Card, a Doctor row, a reason, or a log line, and a source-boundary test enforces the
spelling of every write.

## Consequences

- The dialog matcher `DialogAnchor`/`has_signature`/`corroborate` is **deleted**, the 2026-08-11
  capture is kept byte-for-byte and now feeds an engine evaluation (ADR-0013's addendum), and the
  question "is this a dialog?" is answered by a rule of the manifest, whose id and literals are
  written there, instead of by three hard-coded anchors.
- A rule file is a reviewed artifact with the weight of a port trait: adding a harness means a file,
  a captured screen, and this record's discipline re-applied — not a new standing.
- The residual ADR-0013 stated still applies and is now wider: any rule can lift an `Unknown` from a
  screen that literally displays the words, so a transcript quoting a permission prompt reads
  `Waiting · screen`. It is bounded the same way — a Card with no other signal, over-stating
  attention only, cleared the moment the text leaves the screen.
- herdr's fidelity is *named*, not assumed: the literal-subset rewrite loses some of herdr's shapes,
  the table of losses is in the manifest and the feature file, and herdr remains a comparison point,
  never an authority.
