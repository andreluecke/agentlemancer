# Labels in comments, tests and ADRs

Code comments, test names, acceptance files and ADRs use short labels that were made while the code
was written. They stay as history. This page says what each kind of label means and where the
labelled thing is defined. New code and new documents do not add labels from the first section; they
cite the ADR or state the fact.

The maintainer's working records (iteration task descriptions, rulings, review notes, manual
checks) are private and are not published. You do not need them: every decision is recorded in an
[ADR](adr/README.md), and the code implements it.

## 1. Label families

- **Arc N**, **slice N**, **wave N**, **round N**: development iterations. An arc is a numbered body
  of work, a slice one step of it, a wave or round one batch of changes inside a step.
- **bugfix-N**, **FIX N**: a bug-fixing iteration, and one fix inside it.
- **R*n*, Q*n*, OP-*n*, F-*n*, H*n*** (also **O*n***, **A-Q*n***, **S-*n***, "review finding L12"):
  a ruling or a review finding in the maintainer's private records. The decision itself is in the
  ADR cited beside the label, or in the code the comment sits on.
- **A*n*, S*n*-A*n*, P*n*.*n*, W*n*.*n***: acceptance criteria of one iteration's private task
  description. The behaviour they name is pinned by the test that carries the label.
- **J*n*** (and **J6b**): an end-to-end journey, one test file or test of
  `crates/agentlemancer-e2e/tests`. See the [journey index](#3-journey-index).
- **D1–D5, C1–C8, L1.5, L3.4** and similar short ids: captures and checks made by hand on a real
  machine against a real agent. Where tests use a capture's bytes, they are in
  `crates/agentlemancer-agents/tests/fixtures/` (for example `claude-ledger-d1/`, `claude-ledger-d5/`,
  `omp-d4/`, `opencode-d3/`), each with a README that says what was captured; C1–C8 are the Claude
  Code Sessions named by the constants in `crates/agentlemancer-agents/tests/claude_ledger.rs`.
- **"the desk"**, "desk check", "desk capture", "desk run": a manual check on the maintainer's own
  machine (a real terminal, a real compositor, real agents).
- **"the operator"**: the maintainer. **"the brief"**: an iteration's private task description.
- **`spike_`** (test function prefix, also `spike_ws_`): a measurement test of WezTerm's own
  mechanics, kept so the measurement can be repeated. The files are
  `crates/agentlemancer-e2e/tests/{portal_animation_mechanics,portal_pane_mechanics,screen_text_recognition,workspace_hiding_mechanics}.rs`.
- **Rule *X***: a named rule of one module. See the [rule index](#2-rule-index).

## 2. Rule index

A rule name is local to the module that defines it, so one letter can name two rules in two modules
(Rule S is reconcile's state rule and plan's Summon). Each entry gives the module first. "Defined in"
names the file and the module doc section or the item (function, type) that states the rule.

### `core::reconcile`: what a tick says about each Session

All in `crates/agentlemancer-core/src/reconcile.rs` unless another file is named. The module doc has
one `# Rule X` section per rule.

| Rule | What it rules | Defined in |
|---|---|---|
| Rule L | A Session is alive this tick only with live-process evidence (legs L1 and L2). | module doc "Rule L — live-process evidence"; `liveness_of` |
| Rule L1 | First leg of Rule L: a pid the Session's own harness named is in this tick's process table. | module doc "Rule L", item **L1, named pid**; `liveness_of` |
| Rule L2 | Second leg of Rule L: a process of the Session's own harness sits on the tty of the pane its hooks claimed. | module doc "Rule L", item **L2**; `l2_alive`, `outclaimed_on_pane` |
| Rule F | Freshness: an observation counts only inside its window, and a stamp from the future beyond the clock-skew tolerance is not fresh. | module doc "Rule F — freshness"; `is_fresh` |
| Rule S | State: claims are collapsed per source and resolved; a state other than `Dead` needs a claim and live-process evidence. | module doc "Rule S — state"; `state_when_alive`, `resolve_claims` |
| Rule Tl | The pane-surface channel: the pane title and screen may confirm Busy, end a stale Busy (IDLE) or lift an `Unknown` to Waiting (BLOCKED) (ADR-0030). | module doc "Rule Tl"; `SurfaceVerdict`, `apply_pane_surface`, `title_ends_stale_busy`, `screen_corroborated` |
| Rule Sc | Screen corroboration of Waiting: a permission dialog on the Session's own verified pane lifts `Unknown` to `Waiting` (ADR-0013). Now carried out by Rule Tl's BLOCKED transform. | ADR-0013 "Rule Sc"; in code `screen_corroborated` |
| Rule Tr | A refusal Claude Code recorded ends a Waiting that no hook ended (ADR-0040). | module doc "Rule Tr"; `apply_refusals`, `rule_tr_verdict`, `RuleTrVerdict` |
| Rule D | When a Card with no live-process evidence is `Dead`, and when it is `Unknown` instead. | module doc "Rule D"; `state_without_liveness` |
| Rule Dn | Done: an `Idle` Card whose turn end nobody has looked at reads `Done`; looking at it clears it (ADR-0029). | `derive_done` |
| Rule Dt | The `detached` badge: a Session alive with no terminal of its own (ADR-0006). | module doc "Rule Dt — Detached"; `is_detached` |
| Rule V | Which pane a Session is in, from this tick's own evidence only (the C-tty and C-hook candidates). | module doc "Rule V — the pane"; `rule_v`, `RuleV`, `verified_pane`, `c_tty`, `c_hook`, `drop_contested_panes` |
| Rule P | The one process on a Card's verified pane that is its own, the only target Slay may signal. | `attributed_process` (read by `core::plan`'s Rule X, Slay) |
| Rule C | Contested: the same Session runs in more than one pane; Jump, Call and Slay refuse. | module doc "Rule C — Contested"; `contested_panes` |
| Rule T | Raise: a Session with live-process evidence is Raised automatically unless a person buried it. | module doc "Rule T — Raise"; applied in `reconcile`; `classified_non_sessions` |
| Rule G | Crypts and Chambers: which projects and worktrees are drawn, in which order, with which Cards (ADR-0031). | module doc "Rule G"; `place_in_crypts` |
| Rule W | The `shadowrealm` badge: the Card's verified pane is in the Shadowrealm workspace (ADR-0009). | module doc "Rule W"; `in_shadowrealm` |
| Rule Ln | Lineage: which dead ancestors fold behind a Card and whether it is Superseded (ADR-0012). | module doc opening paragraph; `card_lineage` |

In ADR-0012 and ADR-0037, "Rule Ln" and "Rule C" can also mean two older `core::plan` rules (expand a
Lineage, collapse a Crypt). ADR-0037 replaced both with plan's Rule F.

### `core::plan`: what an action may do

All in `crates/agentlemancer-core/src/plan.rs`. The module doc has a `# Rule X` section for most
rules; each also has a `plan_*` function.

| Rule | What it rules | Defined in |
|---|---|---|
| Rule A | Act only on this tick's truth: an Intent naming a Card not in this tick's `Derived` is refused (Raise excepted). | module doc "Rule A"; `find_card` |
| Rule S | Summon. | module doc "Rule S — Summon"; `plan_summon` |
| Rule Sl | Summon landing with a worktree (ADR-0044). | `plan_summon_with_chamber` |
| Rule R | Resurrect. | module doc "Rule R — Resurrect"; `plan_resurrect` |
| Rule J | Jump. | module doc "Rule J — Jump"; `plan_jump` |
| Rule P | Call. | module doc "Rule P — Call"; `plan_call` |
| Rule X | Slay. | module doc "Rule X — Slay"; `plan_slay` |
| Rule B | Bury. | module doc "Rule B — Bury"; `plan_bury` |
| Rule K | Raise. | module doc "Rule K — Raise"; `plan_raise` |
| Rule N | Rename. | module doc "Rule N — Rename"; `plan_rename` |
| Rule F | `SetFold`: fold or unfold a project, worktree or Lineage row that this tick draws (ADR-0037). | module doc "Rule F — `SetFold`"; `plan_set_fold` |
| Rule Z | Zoom: `z` zooms agentlemancer's own pane the opposite way from what this tick observed (ADR-0033). | module doc "Rule Z — Zoom"; `plan_zoom` |
| Rule U | Undo (ADR-0020). | `plan_undo` |
| Rule Ar | The archive write: re-derive and re-probe from this tick's facts before archiving a worktree (ADR-0020). | `plan_archive_worktree` |
| Rule C | The Contested gate shared by Jump, Call and Slay (reconcile's Rule C). | `contested_refusal` |
| Rule Tg | A cast names a pane, and the facts must be for that pane (ADR-0017). | `target_facts_are_for` |
| Rule Gw | Go to a worktree: revalidate the UI's choice against this tick (ADR-0031). | `plan_go_to_chamber` |
| Rule Pj | Add, hide and unhide a project (ADR-0031). | `plan_project` |
| Rule Rw | Remove a worktree: the gates in order, then the dialog or the removal (ADR-0043); one row of a sweep (ADR-0045). | `plan_remove_worktree`, `plan_removal_row`; the sweep's verdict `SweepVerdict` in `crates/agentlemancer-core/src/sweep.rs` |
| Rule Ft | `d`'s typed confirmation of a forced removal (ADR-0055). | `plan_force_remove_worktree` |
| Rule Sw | The sweep's question and its Yes (ADR-0045). | `plan_sweep` |
| Rule M | Manual moves of a Card (Shift+↑/↓). Removed by ADR-0031; no definition in code. | ADR-0019, ADR-0031 "Manual moves are removed" |

### Worktree pruning and forced removal

| Rule | What it rules | Defined in |
|---|---|---|
| Rule Pe | What `P`'s preview offers: the gates, then every prunable registration git lists. | `crates/agentlemancer-core/src/prune.rs`, `survey_verdict` |
| Rule Pr | What a Yes may write: the fresh survey and git's dry run must match the preview. | `crates/agentlemancer-core/src/prune.rs`, `recheck` |
| Rule Fo | Which results of `d`'s plain removal arm a forced offer (ADR-0055). | `crates/agentlemancer/src/execute.rs`, `force_after_refusal` |

### Session ledger: shared rules (ADR-0049, ADR-0050)

| Rule | What it rules | Defined in |
|---|---|---|
| Rule F+ | Two parts of one total: the first absence wins, in a fixed order; otherwise the checked sum (ADR-0049). The grep finds it as "Rule F". | `crates/agentlemancer-core/src/ledger.rs`, `first_absence`, `Fact::plus` |
| Rule Li | Which ledger answers the book installs, and which it drops as older. | `crates/agentlemancer-core/src/ledger.rs`, `LedgerBook::install` |
| Rule Lc | A read cycle is validated by when it began. | `crates/agentlemancer-core/src/ledger/schedule.rs`, module doc |
| Rule Ls | Which Card the ledger lane reads next. | `crates/agentlemancer-core/src/ledger/schedule.rs`, `LedgerSchedule`, `LedgerSchedule::next` |
| Rule Ar | A source discovered while reading is watched before the reading is published (ADR-0050). Not plan's Rule Ar. | ADR-0050 "Rule Ar"; `crates/agentlemancer-core/src/ledger_driver.rs`, `LedgerDriver::step`, `Discovery` |
| Rule Lw | Which file events on a ledger source can mean its bytes changed. | `crates/agentlemancer/src/ledger_lane.rs`, `ledger_change` |
| Rule Jc | The whole consumed prefix of a JSONL file is re-proved by hash before it is reused. | `crates/agentlemancer-agents/src/ledger_jsonl.rs`, module doc; `ContinuityProof::WholePrefix` |
| Rule Jb | The bounded continuity check for a harness whose files are proved append-only: same file, no shrink, last bytes unchanged. | `crates/agentlemancer-agents/src/ledger_jsonl.rs`, module doc; `ContinuityProof::BoundedTail` |
| Rule Cu (hook half) | Tool time refined by hook records. | `crates/agentlemancer-core/src/ledger/timing.rs`, `refine_tools` |
| Rule Ow (waiting) | opencode's waiting time: an ask stays open until a line that is not an ask closes it. | `crates/agentlemancer-core/src/ledger/timing.rs`, `edge_waiting` |

### Session ledger: Claude Code reader

In `crates/agentlemancer-agents/src/claude_code/ledger.rs` and `claude_code/ledger/timing.rs`.

| Rule | What it rules | Defined in |
|---|---|---|
| Rule Op | Operands: absent or `null` is not recorded, a wrong JSON type makes the reading malformed, a bad number is refused. | `ledger.rs` module doc; `Operand` |
| Rule St | Containers read by the same three outcomes as Rule Op. | `ledger.rs` module doc; `classify`, `Request` |
| Rule Mk | Every record's marker set, `type` and `sessionId` are read and validated before any shortcut. | `ledger.rs` module doc; `Markers`, `markers` |
| Rule Fk | A fork never adds its ancestor's work. | `ledger.rs` module doc; `Ancestry` |
| Rule Fp | A fork's ancestor is proved once per reader, then by a bounded check. | `ledger.rs`, `Proof`, `Shared`; stated in full in `omp/ledger.rs` module doc |
| Rule Cs | Turn starts: a dequeue grouped with the start record that follows it. | `timing.rs` module doc; `turns` |
| Rule Ta | What each `turn_duration` record is (it replaced Rule Tb). | `timing.rs` module doc; `turns`, `REACH_BACK_NS` |
| Rule Tb | A background agent's aggregate `turn_duration` record is left out of turn time. Replaced by Rule Ta; no definition in code. | ADR-0049 addendum of 2026-11-08 |
| Rule Cw | Waiting time. | `timing.rs` module doc; `turns` |
| Rule Cm | Model time: one execution per request, a request id written in two files is one request. | `timing.rs`, `FileTiming::models`; `ledger.rs`, `checkpoint_busy` |
| Rule Cu | Tool time: launches, foreground executions and losses. | `timing.rs`, `FileTiming::tools` |

### Session ledger: omp reader

In `crates/agentlemancer-agents/src/omp/ledger.rs`, `omp/ledger/timing.rs` and `omp/ledger/window.rs`.

| Rule | What it rules | Defined in |
|---|---|---|
| Rule Mr | Records: line 1 is the title slot, line 2 the header, a record's identity is `(id, parentId, timestamp)`. | `ledger.rs` module doc; `OmpFold::record` |
| Rule Op, Rule St | As for Claude Code. | `ledger.rs` module doc; `Operand`, `Money` |
| Rule Mo | A fork's copies are its ancestor's, never the fork's own work. | `ledger.rs` module doc; `step_ancestor` |
| Rule Fp | A fork's parent is proved once per reader. | `ledger.rs` module doc; `Proof`, `Shared` |
| Rule Mc | The latest request's model and the latest completed request's context. | `ledger.rs`, `OmpFold::track_request` |
| Rule Mm | Model time. | `timing.rs` module doc; `requests` |
| Rule Mu | Tool and background-job time. | `timing.rs` module doc; `tools` |
| Rule Mw (waiting) | Waiting time, from `ask`. | `timing.rs` module doc; `tools` |
| Rule Mw (window) | The context window by full provider/model, from `models.yml` over the model cache. | `window.rs` module doc; `WindowOutcome`, `WindowMemo::lookup` |
| Rule Mt | Turns: a turn's segments in the main file. | `timing.rs` module doc; `turns` |

### Session ledger: opencode reader

In `crates/agentlemancer-agents/src/opencode/ledger.rs`, `opencode/ledger/fold.rs`,
`opencode/ledger/timing.rs` and `opencode/ledger/window.rs`.

| Rule | What it rules | Defined in |
|---|---|---|
| Rule Oo | Operands, read like Rule Op. | `fold.rs`, `Num`, `Text` |
| Rule Os | The session row's columns, read per storage class. | `fold.rs`, `SessionRow`; `ledger.rs`, `LEDGER_SESSION_QUERY` |
| Rule Ov | How `session.revert` decides which messages are active. | `fold.rs`, `Revert` |
| Rule Oc | The latest request's model and context. | `fold.rs`, `Fold::model_pair` |
| Rule Oa | Message-write events, opencode's own identity for a message. | `fold.rs`, `Fold::event`; `ledger.rs`, `LEDGER_EVENTS_PAGE_QUERY` |
| Rule Ou | A Session-owned fact is unknown when ownership is not proved. | `fold.rs`, `Fold::ownership_miss`, `owned_or` |
| Rule Ot (turns) | Which user messages count as turns. | `fold.rs`, `PromptParts`, `Fold::turns` |
| Rule Ot (tool) | Tool time. | `timing.rs` module doc; `TimingSet::evidence` |
| Rule Of | The Session's family: descendants found by `parent_id`, then read for timing. | `ledger.rs`, `Phase::Family`, `Phase::Member`, `LEDGER_FAMILY_CHILDREN_QUERY` |
| Rule Ob | Turn time. | `timing.rs` module doc; `TimingSet::turns` |
| Rule Om | Model time: each assistant message with a `step-start` part is one request. | `timing.rs` module doc; `MemberFold::requests` |
| Rule Ow (window) | The context window from opencode's config layers and its models.dev cache. | `window.rs` module doc |
| Rule Ow (waiting) | Waiting time from questions. | `timing.rs` module doc; `edge_waiting` in `crates/agentlemancer-core/src/ledger/timing.rs` |

### `ui`: immersive motion (ADR-0054)

| Rule | What it rules | Defined in |
|---|---|---|
| Rule V | One cosmetic clock: the frame clock is held only while a drawn cell visibly changes. Not reconcile's Rule V. | ADR-0054 item 1; `crates/agentlemancer-ui/src/state.rs`, `UiState::animating` |
| Rule C | Cancellation clears a motion's state before the paint (an overlay, a resize, a focus loss). Not reconcile's Rule C. | ADR-0054 item 7; `crates/agentlemancer-ui/src/state/cosmetics.rs`, `Cancel`, `UiState::settle_frame` |

### No definition

| Rule | Note |
|---|---|
| Rule Q | Used once, in a comment in `crates/agentlemancer/src/doctor.rs`, for the Done badge. No rule of that name is defined; the Done badge is reconcile's Rule Dn (`derive_done`). |

## 3. Journey index

Each journey is a test in `crates/agentlemancer-e2e/tests/` that drives a real agentlemancer in a
private WezTerm. File names are relative to that folder. The description is the file's (or the
test's) own opening line, shortened.

| Journey | File (test) | What it proves |
|---|---|---|
| J1 | `journeys.rs` (`j1_the_morning_after`) | Yesterday's Sessions are on disk; agentlemancer starts and shows them. |
| J2 | `journeys.rs` (`j2_new_arrival`) | A Session that starts while agentlemancer watches grows a Card. |
| J3 | `journeys.rs` (`j3_jump`) | `Enter` on a live Card focuses that Session's pane. |
| J4 | `journeys.rs` (`j4_death_and_resurrection`) | The agent ends, its Card goes Dead, the come-here gesture Resurrects it. |
| J5 | `journeys.rs` (`j5_call_and_slay`) | A living Session is fetched out of another tab, then asked to end. |
| J6 | `journeys.rs` (`j6_the_portal`) | Every arrival lands in one designated pane, and whoever was there is banished. |
| J6b | `journeys.rs` (`j6b_the_portal_spawn_path`) | The Portal's spawn path (Resurrect and Summon) against the real mux. |
| J7 | `journeys.rs` (`j7_the_finder`) | A Session buried before agentlemancer ever ran is found, badged and Raised in the Finder. |
| J8 | `journeys.rs` (`j8_resurrect_resolves_the_agent_through_the_login_shell`) | A Resurrect finds the agent the way the user's own shell does. |
| J9 | `screen_corroboration.rs` | A permission dialog no Integration reported reads Waiting because the sidebar looked at the screen. |
| J10 | `journeys.rs` (`j10_the_query_surface`) | The Finder's query surface: facets, sort, counts (ADR-0016). |
| J11 | `journeys.rs` (`j11_spell_targeting`) | Spell targeting, the destination flow (ADR-0017). |
| J12 | `git_archive.rs` | The archive's destructive git write through a real repository and a running agentlemancer. |
| J13 | `git_archive.rs` | The archive's refusal path. |
| J14 | `finder_gone_folder.rs` | The Finder's facts for a Raised Session whose folder is gone, through the production tick loop (ADR-0022). |
| J15 | `spells.rs` | The Spellbook's production wiring in a real sidebar. |
| J16 | `snappy_tick.rs` (fixture in `../src/snappy_tick.rs`) | Six production wirings of the snappy tick through a running agentlemancer. |
| J17 | `bridge.rs` | Sidebar arming and the focus-reading touch through a real agentlemancer. |
| J18 | `omp_title_journey.rs` | An omp Session becomes a Card and its state follows the pane title while the pane's process owns it. |
| J19 | `omp_fresh_journey.rs` | A fresh omp is alive by its terminal breadcrumb between its first reply and its second. |
| J20 | `claude_title_journey.rs` | A Claude-shaped pane, end to end (ADR-0030). |
| J21 | `opencode_states_journey.rs` | opencode, end to end: Busy, Waiting, Done, no Card for a task subagent. |
| J22 | `done_seen_journey.rs` | Done appears and is cleared by Jump (ADR-0029). |
| J23 | `worktree_list_journey.rs` | The list of projects and worktrees (ADR-0031). |
| J24 | `go_to_worktree_journey.rs` | Go to a worktree. |
| J25 | `worktree_facts_journey.rs` | A worktree's git facts on its row (ADR-0032). |
| J26 | `projects_journey.rs` | Hide a project and unhide it from the Finder. |
| J27 | `zoom_journey.rs` | `z` zooms (ADR-0033). |
| J28 | `width_journey.rs` | The width decides the layout. |
| J29 | `detail_journey.rs` | The detail pane (ADR-0033, ADR-0034). |
| J30 | `preview_journey.rs` | The live preview (ADR-0034). |
| J31 | `finder_wide_journey.rs` | The full-screen Finder. |
| J32 | `layouts_journey.rs` | The same list at several real widths. |
| J33 | `cells_journey.rs` | The cells of a row (ADR-0035). |
| J34 | `click_journey.rs` | Mouse clicks (ADR-0035, ADR-0037). |
| J35 | `dead_toggle_journey.rs` | `.` hides and shows the Dead agents. |
| J36 | `sections_journey.rs` | The sections hidden: every agent under its worktree (ADR-0037). |
| J37 | `fold_journey.rs` | One fold (ADR-0037). |
| J38 | `refusal_hold_journey.rs` | A refused start stays readable. |
| J39 | `opencode_attach_order_journey.rs` | An opencode attach pair inverted on disk reads Busy (ADR-0039). |
| J40 | `opencode_new_session_journey.rs` | Every new opencode Session reads Busy during its first turn. |
| J41 | `summon_journey.rs` | `gentle summon` lands with the worktree (ADR-0042). |
| J42 | `remove_journey.rs` | Remove a worktree (ADR-0043). |
| J43 | `create_journey.rs` | The cockpit creates a worktree (`n`) and Summon lands with it (`s`) (ADR-0044). |
| J44 | `sweep_journey.rs` | Sweep a project's worktrees (ADR-0045). |
| J45 | `spell_input_journey.rs` | A Spell's input (ADR-0045). |
| J46 | `claude_ledger_journey.rs` | The Claude Code ledger reaches `I` and `gentle doctor`. |
| J47 | `opencode_ledger_journey.rs` | The opencode ledger reaches `I` and `gentle doctor`. |
| J48 | `omp_ledger_journey.rs` | The omp ledger reaches `I` and `gentle doctor`. |
| J49 | `immersive_switch_journey.rs` | One world, only the presentation changed (ADR-0051). |
| J50 | `immersive_sheet_journey.rs` | The character sheet over real facts, its Journal following a changing pane. |
| J51 | `immersive_effects_journey.rs` | Real actions animate their own rows (ADR-0054). |
| J52 | `immersive_idle_journey.rs` | The held first gather and the idle mascot (ADR-0054). |
| J53 | `merged_worktree_journey.rs` | A merged branch reads merged. |
| J54 | `forced_remove_journey.rs` | `d`'s typed, forced deletion of a worktree git refused (ADR-0055). |
| J55 | `prune_journey.rs` | `P` prunes a repository's stale worktree registrations. |
| J56 | `timing_journey.rs` | One set of timing stats for every Harness, through the lane, the cockpit, `I` and doctor (ADR-0049). |
| J57 | `spell_steps_journey.rs` | A Spell file's steps: data, one at a time, stop at the first failure (ADR-0057). |
| J58 | `spell_worktree_journey.rs` | A Spell file's `worktree.add` (ADR-0057). |
| J59 | `spell_inputs_journey.rs` | A Spell file's inputs: the field, the picker, every value checked (ADR-0057). |
| J60 | `spell_smoke_journey.rs` | `S`, answers, a real worktree, a held run, a live agent (ADR-0057). |
| J61 | `spawn_quoting_journey.rs` | A single quote no longer refuses any spawn (ADR-0010). |
| J62 | `spell_layout_journey.rs` | Spell layout: tabs, windows and splits beside an earlier Step's pane. |
| J63 | `spell_worked_a_journey.rs` | Worked example (a) from the Spell reference: a branch, its agent and its build side by side. |
| J64 | `spell_worked_b_journey.rs` | Worked example (b): the prompt's bytes and each Harness's prompt form. |
| J65 | `spell_pane_aftermath_journey.rs` | A pane's aftermath: the Kept shell, `then = "close"`, the Handoff and the Final focus. |
| J66 | `end_of_options_journey.rs` | A Summon prompt's words are never a flag, a marker or a Session id. |
| J67 | `spell_keys_journey.rs` | Digits cast Spells from the main screen and the Spellbook, and nowhere else (ADR-0058). |
| J68 | `spell_freshness_journey.rs` | A key claimed twice refuses both; every press reads the folder afresh. |
| J69 | `spell_glyphs_journey.rs` | A Glyph is one character in a fixed two-cell slot, at six widths. |
| J70 | `spell_book_help_journey.rs` | The Spellbook's order and rows, the key map and the footer. |
| J71 | `spell_repo_probe_journey.rs` | `S` reads the selected Card's repository off the input path. |
| J72 | `spell_bar_fit_journey.rs` | The Spell bar fits the footer at every width. |
| J73 | `spell_bar_click_journey.rs` | A first click arms a Bar slot, a second casts it once. |
| J74 | `spell_bar_fade_journey.rs` | An accepted cast flashes its own slot and fades in 1500 ms. |
| J75 | `spell_key_clash_footer_journey.rs` | At 40 columns the footer draws a key clash notice whole (ADR-0058). |
| J76 | `monochrome_journey.rs` | Under `NO_COLOR` a modifier still reaches the terminal. |
| J77 | `final_focus_journey.rs` | The Final focus is one `activate-pane`, confirmed by 15 agreeing read-backs. |
| J78 | `raise_confirmation_journey.rs` | A cross-window Final focus asks for the raise; the transcript says only what the cockpit's client readings show. |
| J79 | `refusal_words_journey.rs` | A refusal that shakes nothing always says why (ADR-0005). |
| J80 | `uncarded_folder_journey.rs` | An agent with no Card is placed by its process's working folder (ADR-0043, ADR-0059). |
| J81 | `stale_breadcrumb_journey.rs` | A breadcrumb older than the omp now on its terminal names nothing (ADR-0028, ADR-0059). |
