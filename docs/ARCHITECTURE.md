# Architecture

A map of the workspace: the crates, their modules, the ports, the threads and the one-way doors.
Each module's contract is its rustdoc (`cargo doc --workspace --no-deps --open`); each decision is
its ADR ([index](adr/README.md)). This page names them and links them; it does not restate them.

ADRs record decisions; the code implements them; descriptive documents (`README.md`, `docs/*`,
`CONTEXT.md`, `docs/ARCHITECTURE.md`) describe the code. If the code contradicts an accepted ADR,
the code has a bug. If a descriptive document contradicts the code, fix the document.
([CONTRIBUTING.md](../CONTRIBUTING.md#decisions-code-and-documents))

The words used here (Card, Session, Harness, Crypt, Chamber, Spell …) are defined in
[CONTEXT.md](../CONTEXT.md).

## Shape

Ports and adapters around a pure core ([ADR-0003](adr/0003-three-port-architecture-pure-reconcile-core.md)).
The core decides and never acts: `reconcile` folds one tick's observations into Card states,
`plan` turns one user intent into commands, a refusal or a confirmation. The binary is the
imperative shell: it gathers observations through the ports, hands them to the core, and executes
the commands the core returns.

## Crates

Dependencies point one way: everything depends on `agentlemancer-core`; only the binary and the
test-only `agentlemancer-e2e` depend on the other crates.

```
                     agentlemancer  (binaries `agentlemancer` and `gentle`)
        ┌──────────┬──────────┬───────────┬───────────┬──────────┐
        ▼          ▼          ▼           ▼           ▼          │
   event-log     store      agents      system        ui         │
        └──────────┴──────────┴─────┬─────┴───────────┘          │
                                    ▼                            │
                            agentlemancer-core  ◄────────────────┘

   agentlemancer-e2e      tests only: depends on all of the above
   agentlemancer-testkit  tests only: used by the tests of agents, system and the binary, and by e2e
```

| Crate | Role | Depends on |
|---|---|---|
| `agentlemancer-core` | The domain as types, the port traits, every decision. No I/O; its only dependency is `thiserror`. | — |
| `agentlemancer-event-log` | The hook event-file format and its reader (a one-way door). | core |
| `agentlemancer-store` | The data-dir layout and `state.json` (one-way doors). | core |
| `agentlemancer-agents` | The three Harness adapters, their ledger readers, process recognition, the hook command line. | core |
| `agentlemancer-system` | The production adapters for the OS, WezTerm and git, Spell processes, the WezTerm bridge. | core |
| `agentlemancer-ui` | Drawing with ratatui; keys and mouse to `KeyOutcome`. | core |
| `agentlemancer` | The shell: the run loop, the threads, the CLI, the hook reporter, `doctor`. | all above |
| `agentlemancer-e2e` | End-to-end journeys against a private WezTerm mux, the QA playground (`gentle-qa`). Never shipped. | all above |
| `agentlemancer-testkit` | Two test helpers: `write_executable`, `can_still_run`. Never shipped. | — |

Workspace lints forbid `unsafe_code` and warn on missing docs; every crate is `publish = false`.

## Modules

One line per module. Test-only modules are listed on each crate's last line.

### `agentlemancer-core`

- `domain` — the CONTEXT.md vocabulary as types: ids, `Card`, `CardState`, `Crypt`, `Catalog`, `TrackingState`, the typestates `VerifiedPane` and `AttributedProcess`.
- `ports` — the nine port traits and the values that cross them; `ports::ledger` (`LedgerReader`, `LedgerReaders`); `ports::fakes` (scripted test adapters, among them `FakeMux`, `FakeProcessTable` and `FakeLedgerReader`, behind the `fakes` feature).
- `events_fold` — `FoldedEvents`: the order-tolerant, duplicate-absorbing fold of hook events.
- `reconcile` — one tick's observations, events and tracking folded into Card states, Crypts and worktree rows, and auto-Raise ([ADR-0031](adr/0031-projects-and-worktrees-observed-from-git.md)).
- `plan` — one `Intent` plus this tick's facts → `Do` / `NeedsConfirm` / `Refuse`.
- `tick_schedule` — the gather cadence, coalescing and stale-drop bookkeeping ([ADR-0024](adr/0024-the-snappy-tick.md)).
- `screen` — which panes are worth a screen read this tick ([ADR-0013](adr/0013-screen-corroboration-of-waiting.md)).
- `rules` — the rule engine's values: rules, gates, matchers, outcomes ([ADR-0030](adr/0030-the-rule-engine-as-an-input-channel.md)).
- `lineage` — which Session continues which; Superseded ([ADR-0012](adr/0012-the-lineage.md)).
- `pane_identity` — the Session living in one pane right now (`gentle raise`).
- `raise` — what the cockpit may say after it asked WezTerm to raise a window ([ADR-0025](adr/0025-the-lua-bridge.md)).
- `finder` — what a Finder query means and which rows it keeps ([ADR-0016](adr/0016-the-query-surface.md)).
- `target` — whether a pane may be a Cast's destination ([ADR-0017](adr/0017-spell-targeting-the-destination-flow.md)).
- `lexicon` — every displayed word in both vocabularies; tested against CONTEXT.md ([ADR-0015](adr/0015-the-lexicon.md)).
- `git_facts` — typed git facts about a worktree ([ADR-0032](adr/0032-read-only-git-facts.md)).
- `github` — pull-request inputs, answers and the `gh` lane's schedule ([ADR-0034](adr/0034-pane-preview-and-pr-facts.md), [ADR-0048](adr/0048-github-enterprise-hosts.md)).
- `preview` — the preview's values and schedule ([ADR-0034](adr/0034-pane-preview-and-pr-facts.md)).
- `short_name` — a worktree's short name ([ADR-0035](adr/0035-one-row-grammar-and-the-worktree-cells.md)).
- `landing` — where a Summon's new pane goes ([ADR-0042](adr/0042-worktree-add-and-summon-from-the-cli.md)).
- `worktree_path` — the `[worktrees] path` template and `Slug` ([ADR-0042](adr/0042-worktree-add-and-summon-from-the-cli.md)).
- `worktree_create` — a branch name read into a creation plan and its refusals ([ADR-0042](adr/0042-worktree-add-and-summon-from-the-cli.md)).
- `worktree_remove` — the removal's scope gates and the proven-merged verdict ([ADR-0043](adr/0043-remove-a-worktree-and-its-merged-branch.md)); `worktree_remove::force` — the forced deletion's loss set and offer ([ADR-0055](adr/0055-delete-a-worktree-with-uncommitted-work.md)).
- `sweep` — which worktree rows a sweep may remove ([ADR-0045](adr/0045-sweep-and-the-spells-input.md)).
- `prune` — what a prune preview offers and what a Yes may write ([ADR-0056](adr/0056-prune-stale-worktree-registrations.md)).
- `spell` — executable Spells as data: entries, refusals, outcomes, the header ([ADR-0023](adr/0023-spells-the-spell-runs.md), [ADR-0045](adr/0045-sweep-and-the-spells-input.md)); its children are the Spell file ([ADR-0057](adr/0057-the-declarative-spell-file.md)):
  `spell::document` (the located TOML tree), `spell::definition` (what a file declares), `spell::check` (the shared checker), `spell::fixed` (the fixed and answered gates), `spell::cast` (what a cast freezes), `spell::steps` (which Step runs next), `spell::result_file` (the `$AGENTLEMANCER_OUTPUT` grammar), `spell::catalog` (Spell keys, glyphs, the catalog; [ADR-0058](adr/0058-spell-keys-glyphs-and-the-dynamic-key-map.md)).
- `options_end` — where another program's argv stops being options ([ADR-0057](adr/0057-the-declarative-spell-file.md)).
- `ledger` — the session ledger's facts and book; `ledger::schedule` (which Card is read next), `ledger::timing` (the four timing stats), `ledger::words` (number formats and quality words) ([ADR-0049](adr/0049-session-ledger.md)).
- `ledger_driver` — the ledger lane's decisions, with no thread ([ADR-0050](adr/0050-ledger-io-model.md)).
- `calendar` — civil dates as day counts.
- `text` — `briefly` and `shell_single_quote`, shared by every crate.
- Tests only: `ledger::tests`, `ledger::timing::tests`, `prune::tests`, `sweep::tests`, `worktree_remove::tests`, `worktree_remove::force::tests`.

### `agentlemancer-event-log`

- crate root — `HookEventV1`, `EventLog` (append, backfill, incremental read, rotation; [ADR-0006](adr/0006-heartbeat-hooks-event-file-rotation-and-claim-standing.md)).

### `agentlemancer-store`

- crate root — `Store`: the data-dir layout, atomic `state.json` load and save.
- `dto` — the private, versioned on-disk shape of `state.json`.

### `agentlemancer-agents`

- `claude_code` — Claude Code: its `~/.claude` tree as a Catalog slice, resume argv, hook Integration; `claude_code::ledger` and `claude_code::ledger::timing` — its ledger reader.
- `opencode` — opencode: its SQLite store read-only, plugin Integration ([ADR-0011](adr/0011-the-tui-plugin-door.md)); `opencode::ledger`, `opencode::ledger::fold`, `opencode::ledger::timing`, `opencode::ledger::window` — its ledger reader.
- `omp` — omp: its session tree, extension Integration ([ADR-0028](adr/0028-omp-harness-and-pane-title.md)); `omp::ledger`, `omp::ledger::timing`, `omp::ledger::window` — its ledger reader.
- `ledger_jsonl` — the shared bounded JSONL cursor the Claude Code and omp readers use.
- `prices` — the versioned price table cost estimates read.
- `recognition` — which Harness one observed process is.
- `hook` — the exact hook command line an Integration installs (a one-way door).
- `install` — the write side of every Integration: plan, drift check, apply.
- Tests only: `must`, `ledger_jsonl::tests`, `claude_code::ledger::tests`, `omp::ledger::tests`.

### `agentlemancer-system`

- `wezterm` — production `Mux`: `wezterm cli` calls, JSON parsed at the edge.
- `ps` — production `ProcessInspector`: `ps`, and Slay's single `SIGTERM`.
- `open_files` — production `OpenFileProbe`s: `ProcFd` (Linux `/proc`) and `Lsof` (macOS) ([ADR-0059](adr/0059-process-facts-seam.md)).
- `login_shell` — the one place a spawn's command line is composed (`/bin/zsh -l -i -c`; [ADR-0010](adr/0010-login-shell-spawn-resolution.md)).
- `repo_probe` — read-only `git`: a folder → its repository and worktree.
- `repo_cache` — the gather worker's cache of repository resolution ([ADR-0024](adr/0024-the-snappy-tick.md)).
- `worktree_probe` — read-only git facts about a project's worktrees ([ADR-0032](adr/0032-read-only-git-facts.md)).
- `worktree_lanes` — the gather worker's memory for the two worktree probe lanes ([ADR-0032](adr/0032-read-only-git-facts.md)).
- `worktree_remove` — production `WorktreeRemover` ([ADR-0020](adr/0020-archive-the-first-git-write.md), [ADR-0055](adr/0055-delete-a-worktree-with-uncommitted-work.md)).
- `worktree_prune` — production `WorktreePruner` ([ADR-0056](adr/0056-prune-stale-worktree-registrations.md)).
- `worktree_create` — production `WorktreeCreator` ([ADR-0042](adr/0042-worktree-add-and-summon-from-the-cli.md)).
- `branch_delete` — production `BranchDeleter` ([ADR-0043](adr/0043-remove-a-worktree-and-its-merged-branch.md)).
- `github` — the `gh` adapter: one read-only GraphQL call per repository ([ADR-0034](adr/0034-pane-preview-and-pr-facts.md)).
- `spell` — Spell discovery, Spell file reads and the supervised Spell process ([ADR-0023](adr/0023-spells-the-spell-runs.md), [ADR-0057](adr/0057-the-declarative-spell-file.md)).
- `bridge` — render, install and remove the WezTerm Lua bridge module ([ADR-0025](adr/0025-the-lua-bridge.md), [ADR-0036](adr/0036-bridge-v2-raises-another-window-on-jump.md)).
- `niri` — `gentle doctor`'s read-only niri window probe ([ADR-0038](adr/0038-bridge-v3-raises-a-window-on-niri.md)).
- `portal` — the portal animation drawn into a designated pane; `portal::frames` — its pure frames.
- `tick_trace` — the opt-in tick trace writer, on its own thread.
- Tests only: `isolated_test`.

### `agentlemancer-ui`

- `view` — what the UI may see this frame, and the flat row list drawing and input share.
- `state` — view state: selection, overlays, the last outcome; `state::cosmetics` — motion state ([ADR-0054](adr/0054-motion-title-footer-mascot-reading-progress.md)).
- `input` — keys and mouse in, `KeyOutcome` out; the `?` key map.
- `render` — drawing one frame; `render::cockpit` (the frame's geometry and the detail pane; [ADR-0033](adr/0033-the-cockpit.md)), `render::finder`, `render::overlays`, `render::immersive` (the character sheet; [ADR-0052](adr/0052-character-sheet-and-journal.md)), `render::ledger` (which ledgers to read, and their glances), `render::effects`, `render::mascot`, `render::title` ([ADR-0054](adr/0054-motion-title-footer-mascot-reading-progress.md)), `render::spell_bar`.
- `cells` — a worktree's development, review and merge cells ([ADR-0035](adr/0035-one-row-grammar-and-the-worktree-cells.md)).
- `catalog` — the Catalog as the Finder needs it.
- `notice` — degradation as drawable data.
- `animation` — the pure half of motion ([ADR-0054](adr/0054-motion-title-footer-mascot-reading-progress.md)).
- `spellbook` — the Spellbook overlay; `spellbook::form` — a Spell file's input form.
- `spell_bar` — the Spell bar's pure half; `spell_glyph` — the rule a Spell glyph is judged by ([ADR-0058](adr/0058-spell-keys-glyphs-and-the-dynamic-key-map.md)).
- `theme` — glyphs, labels and colours; `theme::roles`, `theme::glyphs`, `theme::load`, `theme::decoration` ([ADR-0014](adr/0014-the-design-system-loader.md), [ADR-0051](adr/0051-presentation-theme-mode.md)).
- `terminal` — raw mode, the alternate screen, drawing and reading keys.
- Tests only: `lineage_vitals_tests`, `sweep_tests`.

### `agentlemancer` (the binary)

- `main`, `bin/gentle` — the two binaries, each a two-line call of `real_main` ([ADR-0060](adr/0060-the-short-binary-is-gentle.md)).
- `cli` — argument parsing for every subcommand.
- `run` — the run loop and `Shell`; its children are the shell's half of each feature: `run::finder_shell`, `run::portal_shell`, `run::lanes_shell`, `run::creation_shell`, `run::spell_shell`, `run::sweep_shell`, `run::prune_shell`, and `run::e2e_probe` (the journeys' observer: `observing` in debug builds and the `e2e-probe` feature, `inert` otherwise).
- `poll` — the `Wake` channel, the ticker, the input reader and the animation beats.
- `watch` — file watchers on the event log and `state.json`.
- `gather` — one tick's crossing of every port, with no decisions.
- `execute` — interpreting a `Command`: the only place that acts on the world.
- `clock` — the one place a clock is read.
- `harnesses` — the production adapters and the log-line → hook-event mapping.
- `reporter` — the hook reporter, `agentlemancer hook <harness>` (a one-way door).
- `integration` — `integration install|uninstall`: plan, show, confirm, apply.
- `doctor` — `gentle doctor`: one headless tick, reported.
- `config` — `config.toml`; `hide` — its `[worktrees] hide` patterns; `paths` — every default path.
- `sidecar` — `portal.json` and `hints.json` beside `state.json`.
- `portal` — the Portal as one tick confirms it ([ADR-0007](adr/0007-arrival-integrity-spawn-receipts-auto-designation.md)).
- `rules` — the compiled-in rule file's parser ([ADR-0030](adr/0030-the-rule-engine-as-an-input-channel.md)).
- `bury` — Bury's undo slot and archive offer ([ADR-0020](adr/0020-archive-the-first-git-write.md)).
- `raise` — `gentle raise`; `summon` — `gentle summon`; `project` — `gentle project`; `worktree` — `gentle worktree add|remove`.
- `removal` — the one sequence a requested removal runs ([ADR-0043](adr/0043-remove-a-worktree-and-its-merged-branch.md)).
- `creation` — the `n` key's creation thread ([ADR-0044](adr/0044-the-cockpit-creates-a-worktree-and-summon-lands-with-it.md)).
- `sweep` — `R`'s survey and removals off the UI thread ([ADR-0045](adr/0045-sweep-and-the-spells-input.md)).
- `prune` — `P`'s threads ([ADR-0056](adr/0056-prune-stale-worktree-registrations.md)).
- `preview_lane`, `github_lane` — the preview and `gh` lanes ([ADR-0034](adr/0034-pane-preview-and-pr-facts.md)).
- `ledger_lane` — the ledger lane; `timing_input` — the event history the timing stats read ([ADR-0050](adr/0050-ledger-io-model.md)).
- `spell` — executable Spells: discovery, UI actions, the background run ([ADR-0023](adr/0023-spells-the-spell-runs.md)).
- `spell_file` — the Spell file's TOML boundary; `spell_check` — the checker's I/O half; `spell_steps` — the step engine (with `spell_steps::shell_ports`); `spell_cli` — `gentle spell new|check` ([ADR-0057](adr/0057-the-declarative-spell-file.md)).
- `spell_catalog` — the catalog scan; `spell_repo` — the executable Spell's repository ask ([ADR-0058](adr/0058-spell-keys-glyphs-and-the-dynamic-key-map.md)).
- `terminal` — the terminal-writer boundary and its source check ([ADR-0026](adr/0026-inert-terminal-boundaries.md)).
- Tests only: `isolated_test`, `test_doubles`, `worktree_acceptance_tests`, `worktree_gather_tests`, `removal::tests`, `run::tests` and `run::*_tests` (`archive_undo`, `creation`, `github_lane`, `go_to_worktree`, `header_hide`, `lane_life`, `ledger_lane`, `motion_shell`, `preview_lane`, `queued_click`, `refusal_words`, `snapshot_installation`, `sweep`).

### `agentlemancer-e2e` (tests only)

- crate root — the journeys' harness: a real `agentlemancer` inside a private headless mux.
- `git_fixture` — a hermetic git repository with one linked worktree ([ADR-0021](adr/0021-the-e2e-git-fixture.md)); `git_fixture::estate` names its worktree scenarios' branches ([ADR-0032](adr/0032-read-only-git-facts.md)).
- `playground` — the QA playground's sandbox (`gentle-qa`, [docs/QA.md](QA.md)).
- `bounded` — the process-group-bounded runner of the live checks.
- `live_omp`, `live_sandbox` — a real omp against a local model, and the sandbox live agents run in.
- `snappy_tick` — the state-driven fixture for the tick journeys ([ADR-0024](adr/0024-the-snappy-tick.md)).
- `config_inject` — composing `[theme] mode` into a test's own config.
- Binaries: `gentle-qa` (the playground's driver), `portal-demo` (draws the shipped portal into a tty you name), `ledger-capture` (captures ledger sources for fixtures), and the fixture programs `tests/ledger_efficiency.rs` measures.

### `agentlemancer-testkit` (tests only)

- crate root — `write_executable` (no `ETXTBSY`) and `can_still_run`.

## Ports

Nine traits in `agentlemancer_core::ports`. Everything else is concrete.

| Port | Production adapter | Why it is a port |
|---|---|---|
| `Mux` | `system::wezterm::WeztermCli` | WezTerm is external; tests must never touch the user's. |
| `ProcessInspector` | `system::ps::PsShellOut` | The OS process table has no local stand-in. |
| `OpenFileProbe` | `system::open_files::{ProcFd, Lsof}` | The OS file table varies by OS ([ADR-0028](adr/0028-omp-harness-and-pane-title.md), [ADR-0059](adr/0059-process-facts-seam.md)). |
| `HarnessAdapter` | `agents::{ClaudeCode, Opencode, Omp}` | The Harness is what varies ([ADR-0002](adr/0002-hooks-on-disk-state-detection.md)). |
| `LedgerReader` (set: `LedgerReaders`) | `agents::{claude_code::ClaudeLedgerReader, opencode::OpencodeLedgerReader, omp::OmpLedgerReader}`, wrapped by the binary's `timing_input::TimedReader` | One reader per Harness ([ADR-0049](adr/0049-session-ledger.md)). |
| `WorktreeRemover` | `system::worktree_remove::GitWorktreeRemover` | Destructive git write ([ADR-0020](adr/0020-archive-the-first-git-write.md), [ADR-0055](adr/0055-delete-a-worktree-with-uncommitted-work.md)). |
| `WorktreePruner` | `system::worktree_prune::GitWorktreePruner` | git write ([ADR-0056](adr/0056-prune-stale-worktree-registrations.md)). |
| `WorktreeCreator` | `system::worktree_create::GitWorktreeCreator` | git write that runs the repository's hooks ([ADR-0042](adr/0042-worktree-add-and-summon-from-the-cli.md)). |
| `BranchDeleter` | `system::branch_delete::GitBranchDeleter` | git write ([ADR-0043](adr/0043-remove-a-worktree-and-its-merged-branch.md)). |

## Dependency strategy

A dependency is a port when it is external and has no cheap local stand-in. The four git writes
are ports for a different reason: each has one production adapter, and each needs every failure
shape testable without touching a user's repository. Each port's rustdoc says why it is one.

Concrete, with local substitution in tests:

- Our own data dir, `state.json` and event files: a temp dir per test, which exercises the real
  atomic rename, append, rotation and corruption handling.
- Read-only git (`repo_probe`, `worktree_probe`): real temp repositories.
- Harness files: temp `~/.claude` trees, SQLite fixture databases and omp roots, inside each adapter.
- The terminal: ratatui's `CrosstermBackend` / `TestBackend`.
- The WezTerm bridge: the generated Lua module run under a real `wezterm` against fake panes.
- File watchers: they only produce `Wake`s; core tests feed snapshots directly.
- The clock: data, not a port. The shell stamps a `Timestamp`; the core never reads a clock.

## Threads

The UI thread owns the installed state, plans every intent and runs `execute`. Other threads observe, or carry out
the one job they were handed (a creation, a sweep, a prune, a Spell's Step), and answer only through the `Wake`
channel (`poll::Wake`); the UI thread reaches each through that thread's own channel.
([ADR-0024](adr/0024-the-snappy-tick.md))

| Thread | Gets from the UI thread | Sends back |
|---|---|---|
| ticker (~1 s) | — | `Wake::Tick` |
| input reader | — | `Key`, `Mouse`, `Focus`, `InputFailed`, `InputEnded` |
| file watchers | — | `Events`, `State`, `WatchFailed` |
| animation beats | — | `Shake`, `Frame` |
| gather worker (owns the ports and caches) | one `GatherRequest` at a time, sample commits | `Gathered` (one whole snapshot) |
| preview lane | which pane to watch | `Previewed` ([ADR-0034](adr/0034-pane-preview-and-pr-facts.md)) |
| `gh` lane | which pull requests to ask | `Github` ([ADR-0034](adr/0034-pane-preview-and-pr-facts.md)) |
| ledger lane | which Cards to read | `Ledger` ([ADR-0050](adr/0050-ledger-io-model.md)) |
| creation, sweep, prune | one job | `Created`, `Swept`, `Pruned` |
| Spell check, step and run threads | one cast | `Spell` ([ADR-0057](adr/0057-the-declarative-spell-file.md)) |
| Spell catalog scan, Spell repository ask | one scan / one ask | `SpellCatalog`, `SpellRepo` ([ADR-0058](adr/0058-spell-keys-glyphs-and-the-dynamic-key-map.md)) |

The tick: the UI thread folds new hook events, posts a request stamped with the current action
generation, and the worker observes, reconciles provisionally and reads the screens it was allowed
to. The UI thread installs the snapshot only if no mutating action ran since the request; otherwise
it drops the whole snapshot and asks again. It then reconciles against the current events, saves
tracking if it changed, and draws. Only the UI thread writes `state.json`.

## Cross-cutting invariants

Each is enforced in code; the module named holds the details.

- **Time is data.** Only the shell reads a clock (`agentlemancer::clock`); the core computes
  freshness from the `Timestamp`s it is handed.
- **`VerifiedPane` and `AttributedProcess`.** An action's pane or process can be minted only by
  `reconcile` from the current tick, so a cached pane id or an arbitrary pid cannot be acted on
  (`core::domain`, [ADR-0004](adr/0004-arrivals-placement-call-as-move-banish-as-sigterm.md)).
- **One outcome per Command.** `execute` reports exactly one outcome for every command it runs.
- **Whole-snapshot publication.** A gather result is installed whole at the action generation
  that requested it, or dropped whole (`agentlemancer::run`, [ADR-0024](adr/0024-the-snappy-tick.md)).
- **Focus readings are gesture evidence only.** A `list-clients` reading can nominate a pane for an
  armed Cast and rank the go-to picker; it grants no Card, state or command
  ([ADR-0025](adr/0025-the-lua-bridge.md)).
- **Absence is data.** `skipped` lists and `Option` fields carry what could not be read from the
  ports to the screen; nothing is dropped between gather and draw.
- **The fold is total.** `reconcile` and `FoldedEvents` accept any input, replays and reorderings
  included, without panicking or producing an impossible state; they are the property-test
  surface.

## One-way doors

What another program or an older agentlemancer will keep reading or writing. Add-only, versioned,
reviewed like a public API (PRINCIPLES.md "Reversibility").

| Door | Owner (its rustdoc holds the contract) | ADR |
|---|---|---|
| The hook command line (`agentlemancer hook <claude\|opencode\|omp> --events-root <dir>`) and the canonical binary name `agentlemancer` it embeds | `agents::hook`, `agentlemancer::reporter`, `agentlemancer::cli` | [ADR-0002](adr/0002-hooks-on-disk-state-detection.md), [ADR-0060](adr/0060-the-short-binary-is-gentle.md) |
| The hook event files (`events/<program>-<session>.jsonl`, `HookEventV1`) | `agentlemancer-event-log` | [ADR-0002](adr/0002-hooks-on-disk-state-detection.md), [ADR-0006](adr/0006-heartbeat-hooks-event-file-rotation-and-claim-standing.md) |
| `state.json` (schema v1, pinned by `crates/agentlemancer-store/tests/state_file.rs`; each key added by the ADR that needed it) | `agentlemancer-store` (`dto`) | — |
| The data-dir layout (`state.json`, `events/`, and the names `portal.json`, `hints.json`) | `agentlemancer-store`, `agentlemancer::sidecar`; the default location in `agentlemancer::paths` | [ADR-0005](adr/0005-focus-slot-shadowrealm-and-refusal-hints.md) (`hints.json`), [ADR-0007](adr/0007-arrival-integrity-spawn-receipts-auto-designation.md) (`portal.json`) |
| What an Integration install writes (the Claude Code hook entries, the opencode plugin, the omp extension, the WezTerm bridge module and its version line) | `agents::install`, `system::bridge` | [ADR-0011](adr/0011-the-tui-plugin-door.md), [ADR-0028](adr/0028-omp-harness-and-pane-title.md), [ADR-0025](adr/0025-the-lua-bridge.md) |
| The Spell header and the `AGENTLEMANCER_*` environment | `core::spell` | [ADR-0045](adr/0045-sweep-and-the-spells-input.md) |
| `config.toml` (a soft door: keys are only added, never repurposed or removed; every key is optional) | `agentlemancer::config` | — |

## Acceptance features

Behaviour is specified as Gherkin in [`docs/acceptance/*.feature`](acceptance/); each scenario
names the tests or checks that hold it.
