# Development Principles

How code is designed, written, and reviewed in agentlemancer. Adapted from the principles of
[topocraft-rs](https://github.com/andreluecke/topocraft-rs) (`NOTICE`); the lens names are kept
verbatim so citations transfer between the projects.

**How to use it:** when a decision needs justification, cite a lens from this file *by name* — in
ADRs, in reviews, and (sparingly) in comments. If a decision doesn't match any lens here, write
down the reasoning you *are* applying, so future reviewers can audit it. When two lenses conflict
(they will — YAGNI vs Reversibility is the classic), name both and state the trade-off; a silent
winner is how principles erode.

## Prime directive

**First, do no harm to the observed; second, never lie about state.** agentlemancer is an external
observer (ADR-0001) of other programs' processes, config, and data. The failure modes that matter
are: corrupting a Harness's config or session data, degrading the user's agent sessions via
installed Integrations (which run even when agentlemancer is off — ADR-0002), acting on the wrong pane,
and showing a wrong state — Idle when an agent is Waiting is the cardinal sin, because the whole
point of the sidebar is "does this need me?". Raw performance is a non-goal: the work is a ~1s poll
and a paint; it merely must stay unnoticeable on the machine it shares with real work.

Reading a Harness's SQLite database read-only is observation, not harm (ADR-0049, ruling of
2026-10-29): SQLite's creation or update of the `-shm` coordination file on a read-only open of a
WAL database is permitted, for the ledger reader and the Catalog alike; the database file and its
`-wal` are never written, and a database is never opened `immutable=1`.

## Design lenses

### Boring Tech First
Prefer mature, well-understood technology; a novel choice needs a written reason that outweighs
its operational risk. Applied here: ratatui + crossterm, serde, notify, rusqlite (read-only),
`unicode-segmentation` (pinned `=1.13.3` in the UI crate only, ADR-0057's 2026-11-12 amendment on the glyph: a Spell's `glyph` must be exactly one grapheme cluster, so the standard segmenter judges it — already locked through ratatui, no new package, never a hand-rolled rule);
`wezterm` and `git` are shelled out to, never linked; no async runtime — a poll loop, threads, and
channels. Few dependencies, only where most of the library is used.

### Reversibility
Distinguish one-way doors from two-way doors, and demand more evidence for one-way decisions. A
one-way door is anything that outlives an agentlemancer upgrade, or that another program, a script, or a
user's own file already spells. Each is add-only (versioned where it carries a version), owned in
one place, and reviewed like a public trait. This project's one-way doors:

- **The hook contract** (ADR-0002; `agentlemancer_agents::hook`, `agentlemancer::cli`): the reporter command
  line every Harness Integration installs, `agentlemancer hook <harness> --events-root <dir>`, with the
  canonical `agentlemancer` binary's absolute path and the event root pinned into it (`agentlemancer::paths`),
  and the add-only set of Claude Code hook events it is installed for (`claude_code::HOOK_EVENTS`,
  ADR-0006).
- **The event-file format** (`agentlemancer-event-log`, `HookEventV1`): versioned, add-only lines,
  including the `program` key, the `claude-code`/`opencode`/`omp` wire names
  (`HarnessKind::wire_name`), the event-kind strings (the TUI plugin's own
  `agentlemancer.session.attached` among them, ADR-0011), and the event-file and rotation-archive naming
  (ADR-0006).
- **The generated Integration files**: the opencode server plugin and `tui-v2` TUI package
  (ADR-0011), the omp extension (ADR-0028), and the WezTerm Lua module (ADR-0025). Each carries a
  frozen marker (`agentlemancer_agents::install`, `agentlemancer_system::bridge::MODULE_MARKER`) so a newer
  agentlemancer can recognize, replace, and uninstall an older one's file.
- **The focus feed is retired** (ADR-0025's 2026-11-13 amendment): bridge v5 writes no `bridge/focus.jsonl`
  and the cockpit reads none — `wezterm cli list-clients` is its only source of a focused pane id. A feed an older
  module wrote is left where it is, never deleted and never mentioned (`gentle doctor` has no `feed:` row); it is no
  longer a door.
- **The `state.json` schema** (`agentlemancer-store`'s private versioned DTO), including the record keys
  that keep retired spellings (`tracked`, `program`, `group`, `group_order`) and the optional,
  add-only `adopted` (ADR-0008, ADR-0011), `lineage_expanded` (ADR-0012), `seen` marks (ADR-0029,
  never pruned), and `projects_added`/`projects_hidden` (ADR-0031).
- **The data-dir layout** (`agentlemancer_store`, `agentlemancer::paths`, `agentlemancer::sidecar`): `state.json`,
  `events/`, `integrations/opencode-tui/`, `portal.json`, `hints.json` (a `bridge/` an older build created is left
  alone).
- **`config.toml`**, a *soft* one-way door (`agentlemancer::config`): keys are added, never repurposed or
  removed, and the `[programs]` table keeps its spelling.
- **The `gentle` subcommand names** (ADR-0015): keybindings, scripts, and WezTerm configs already spell
  them.
- **The Spell environment** (ADR-0023, ADR-0045): the `AGENTLEMANCER_*` names a Spell receives —
  `AGENTLEMANCER_INPUT`, the line typed for a Spell that asks for one, is the newest — add-only and
  unversioned.
- **The Spell file** (ADR-0057): the `version = 1` TOML envelope, the four Step kinds' field names, the `{input.<id>}`/`{steps.<id>.<result>}`
  reference grammar, the `AGENTLEMANCER_INPUT_<ID>`, `AGENTLEMANCER_STEP_<ID>_<RESULT>` and `AGENTLEMANCER_OUTPUT` names a `run` Step receives
  (a `pane` Step receives the first two, in the environment of the `wezterm cli` process that opens its pane — `SpawnEnvironment` is not a door), the
  `pane` Step's values `at` (`tab`, `window`, `split`), `direction` (`right`, `down`, `left`, `up`), `percent` (an integer from 10 to 90), `anchor`, `then = "close"`,
  `focus = true`, `title` and `prompt`, the `pane` Step's command wrapper (`/bin/zsh -l -i -c`, the command in a fresh `zsh -c`, then an interactive login shell)
  and the `key=value` result-file grammar — add-only and versioned by `version`. A `CancelRequest` is not a door: it never leaves the process.
- **The Spell bar** (ADR-0058's 2026-11-13 amendment) adds no door: no config key, CLI flag, persisted shape, data-dir file, log or telemetry. Its arming and fade are memory only, its click is the digit's own initiation (the same fresh read and refusals), and its words — a Spell's name and file name — reach the terminal only through the inert boundary (ADR-0026), minted once at the interpolation and cut by whole graphemes after it.
- **The Spell header** (ADR-0045): `# agentlemancer: input "<label>"` within a Spell's first 16 lines and
  4096 bytes; add-only — a new key is a new spelling after `# agentlemancer:`, never a new meaning of
  `input`; whatever cannot be read is a diagnostic, never a guess.
- **Names matched outside agentlemancer**: the `shadowrealm` workspace name a `SwitchToWorkspace` binding
  in a user's `wezterm.lua` would spell (a door "in the weak sense", `agentlemancer_core::ports`), and the
  Harness process names `agentlemancer_agents::recognition` recognizes (add-only, like the wire names).
- **The tick-trace JSON-lines format** (`AGENTLEMANCER_TICK_TRACE`): a diagnostic, but kept add-only
  (ADR-0024), so it is counted here.

Everything behind the Adapter seam is a two-way door — that is much of why the seam exists — and
domain types derive no `serde`, so a domain refactor cannot change a file format
(`agentlemancer_core::domain`).

Two files are deliberately *not* one-way doors, and are documented as such where they live
(`agentlemancer::sidecar`, ADR-0005): `portal.json` holds `WezTerm` ids that die with the mux, and
`hints.json` holds which refusals have already explained themselves. Losing either costs one
command. Their *names* are part of the data-dir layout, which is a door; their contents are not.

### Hyrum's Law
Every observable behavior of an interface will be depended on. Here, *observable behavior includes
persisted artifacts*: every one-way door listed under Reversibility. File formats get the same
review bar as public trait changes. agentlemancer is also on the *consuming* side of other programs'
observables — some offered for others to build on (Claude Code's hooks, opencode's plugin events,
omp's extension events, `wezterm cli`, WezTerm's Lua API), some internal (Claude Code's transcripts
and `~/.claude/sessions/<pid>.json`, opencode's SQLite schema, omp's session files and per-terminal
breadcrumbs, the titles and screen text a Harness draws in its pane — ADR-0028, ADR-0030). Internal
ones are best-effort by policy: verify before trusting, degrade honestly when they change, never let
a parse failure of someone else's file crash the sidebar.

### Blast Radius
Bound the impact of any single failure; one component's collapse must not cascade. Grounding:
killing agentlemancer affects nothing (ADR-0001); everything it installs into a Harness is
fire-and-forget and exits 0 whatever happens, so a broken agentlemancer never degrades an agent session
(ADR-0002, `agentlemancer::reporter`); and every `wezterm cli` call carries `--no-auto-start`, so
agentlemancer never starts a mux server (ADR-0009).

Every place agentlemancer writes, executes, signals, or reaches outside its own data dir is a row of
the census in [blast-radius.md](blast-radius.md), grouped by boundary class. **A change that
introduces a new boundary adds its row there in the same change**: a census that stopped at the
comfortable rows would be exactly the lie this lens exists to prevent.

### Pure Core, Imperative Shell
Logic that can be pure must be pure; I/O lives at the edge in thin, replaceable drivers. State
derivation — folding observations and hook events into card states — is a pure function; the poll
loop, file watchers, process inspection, and `wezterm cli` calls are the shell. Parse, then
decide, then act — never interleave deciding with acting.

### Parse, Don't Validate
Convert unstructured input into a type that makes illegal states unrepresentable, once, at the
boundary. `wezterm cli list` JSON, hook event lines, and opencode rows are parsed into typed
structs at the edge; the pane `cwd` URL is stripped to a `PathBuf` there; downstream code cannot
re-encounter the error. Never return `bool` + the original data.

### Fail at Install Time, Not Session Time
The adaptation of topocraft-rs's "fail at load time": every error class moved from "mysteriously
degraded claude session next week" to "refused at `agentlemancer integration install`" pays for itself
immediately. Install validates the settings merge, shows exactly what it writes, and aborts
untouched on anything unexpected; it never leaves a half-installed integration. Runtime drift
(hook entries from an older agentlemancer, an internal file whose format changed) is *surfaced*, never
silently guessed around.

> **2026-08-27, scoped Spell exception to Fail at Cast Time.** agentlemancer cannot preview or vouch for
> arbitrary user-owned executable code. A Spell runs only on an explicit Cast, with the user's
> ordinary OS authority. agentlemancer instead vouches for its own channel: captured bytes are never
> commands and are scrubbed before rendering. This is not a sandbox; Blast Radius lists it as
> executing user-owned code.

### Errors Are Written for Agents
The reader who must act on an error is increasingly an LLM with no ambient context. An error
carries: **position** (file/pane/session where one is involved), **what was expected**, **what was
found**, and, when known, **the remedy**. "failed to parse settings" with no path is a defect,
not a style issue.

### Idempotency & Replay
Any cross-process operation tolerates retries; design for at-least-once from the start. Hook event
files are append-only; agentlemancer reconstructs all state from disk on startup (the backfill design,
ADR-0002) — never a second source of truth for something the files already know. Poll ticks
tolerate missed and duplicate observations. Integration install/uninstall are idempotent.

### Defense in Depth
Assume each signal will fail. Hooks *and* `sessions/<pid>.json` *and* transcript mtime *and*
process liveness — no single source is the safety net for a state claim, and Waiting (the state
that summons a human) is never derived from a single stale signal. When the signals are
insufficient, the card says so honestly rather than defaulting to a plausible state.

### Observability Before Optimization
Measure before tuning; no "this is faster" claim without numbers. Record losslessly now, derive
later: raw hook events are kept as received, states are derived — so a state-derivation bug is
fixable retroactively.

### YAGNI, With a Seam Test
Three concrete uses before an abstraction; for seams: **one adapter means a hypothetical seam, two
adapters means a real one**. `HarnessAdapter` is real — Claude Code, opencode, and omp each
implement it. Deferred by name, with no pre-built extension points: full-text transcript search (a
Finder `body` facet waits on it); a user-editable rule file (ADR-0030: the seam exists,
the knob does not); the Spells' declarative and protocol work, so Spell output stays text
(CONTEXT.md "Spell"); and any plugin point for Harnesses agentlemancer does not
ship — a new Harness is a new adapter in the workspace.

### Module Boundaries Are Task Boundaries
A module is shaped so one person, or one coding agent, can change it through its public interface
and its own tests without editing its neighbours. Apply it as a test on your change: if a routine
change (a key, a fact on screen, a state rule) has to edit the internals of three or more modules,
the boundaries are wrong. Say so in the pull request and fix the boundary, not the process.

### Cost of Change
Quality attributes that protect change-friendliness — clean seams, test seams, reversible storage
— are worth more than micro-optimizations. Debt compounds: pay it down before it taxes every
feature, not after.

## Rust standards

The standards exist to make the lenses mechanical. `cargo clippy` and `cargo test`, locally and in
CI (`.github/workflows/ci.yml`), are the reviewer of record for everything listed as enforced.

### Ownership before cleverness
- `#![forbid(unsafe_code)]` in every crate. No exceptions.
- **Owned data at interfaces.** Fields and return types are `String`, `Vec<T>`, `PathBuf` — clone
  at boundaries rather than threading lifetimes through structs. Borrows live inside function
  bodies. A struct with a lifetime parameter at a seam is a design smell to justify in review.
- No self-referential types, no interior mutability at seams. `Rc`/`Arc` only where shared
  ownership is the *domain* semantics, not as a lifetime escape hatch.
- Generics remove duplication for callers that exist; `dyn Trait` at seams where the
  implementation is chosen at runtime (adapters). Never generic parameters for hypothetical
  callers.

### Types
- **Newtype every identifier**: `SessionId`, `PaneId`, `TabId`, `WindowId`, … — no bare
  `String`/`u64` crosses an interface. The compiler should make "passed the pane id where the
  session id goes" impossible.
- **Enums for every closed set.** Card state, actions, and event kinds are closed enums;
  `#[non_exhaustive]` only where the set is open *by design*.
- **Exhaustive matches on domain enums** — no `_` arm — so adding a variant (a new card state, a
  new Harness) breaks compilation at every point that must consider it.
- **States as types where misuse is plausible**: an unverified pane observation and a live,
  this-tick-verified pane target are different types when that lets the compiler rule out acting
  on stale data. Don't chase typestate ceremony where misuse isn't plausible.

### Errors
- `thiserror` enums **per boundary**, not one god error. A caller matches on the variants it can
  act on.
- **Retriable vs terminal is structural** — encoded in the type, never recovered by string
  inspection.
- Library code never panics on input — and "input" includes other programs' files, which change
  under us by design. No `.unwrap()`/`.expect()` outside tests, except provably infallible cases,
  each carrying a comment stating the invariant (enforced: `clippy::unwrap_used`,
  `clippy::expect_used`).
- `anyhow` at most in the binary crate; every library boundary has typed errors.
- **No silent failures.** Errors are never swallowed, masked, re-coded as success, left unlogged,
  or discarded; they propagate by default. Best-effort surfaces are the norm here — state
  detection itself is best-effort — and that is not an exception to this rule: a best-effort
  surface must be documented as such and record the absence honestly (`None`, `Unknown`) — never
  fabricate a value, never hide that degradation occurred.

### Traits & seams
- A trait exists when two implementations exist. Until then, a concrete type. The exception is a
  port in front of a destructive git write: `WorktreeRemover`, `WorktreePruner`, `WorktreeCreator`
  and `BranchDeleter` each have one production adapter and are traits anyway, because their blast
  radius and rare failure shapes can be tested only through a substitute (`docs/ARCHITECTURE.md`
  "Dependency strategy").
- Traits used behind `dyn` stay object-safe; check this when adding methods.
- **Doc comments state the whole interface** — invariants, ordering constraints, error modes,
  units — everything a caller must know, not just what the signature already says.

### Modules & visibility
- `pub(crate)` is the default; `pub` is a reviewed decision. Explicit re-exports — no
  `pub use internal::*`.
- The public surface of a module is its seam: small enough to hold in one head, deep enough to be
  worth learning. Apply the deletion test to any module that only forwards.
- **Every `pub` item carries a doc comment** (enforced: rustc `missing_docs`). It must say what
  the signature cannot — meaning, units, invariants, error modes — not restate the identifier.

### Naming & vocabulary
- [CONTEXT.md](../CONTEXT.md) vocabulary is used *verbatim* in code: `Card`, `Session`, `Catalog`,
  `Summon`, `Resurrect`, `Bury`, … The "Avoid" lists apply to identifiers too — no `delete` where
  `bury` is meant, no `instance` where `session` is meant.
- New domain terms crystallizing in code go back into CONTEXT.md in the same change.

### Testing
- **The interface is the test surface.** State derivation is tested by feeding observations and
  events and asserting on card states; no test reaches past a seam into private state. The one
  exception is on purpose: the `crates/agentlemancer/src/run/*_tests.rs` modules are child modules
  of `run` and read the `Shell`'s private fields (its tracking, store and undo), because the
  event loop has no smaller seam to assert through.
- Tests describe behavior and survive refactors. A test that must change when the implementation
  changes was testing past the interface — rewrite it, don't patch it.
- Property-based testing (`proptest`) for state derivation: random event/observation orderings
  must never produce an impossible state (wrong answers there are silent — prime directive).
- Replace, don't layer: when a deeper interface exists, delete the shallow tests it obsoletes —
  and name that replacement in the change description.
- **Tests are never skipped, disabled, or weakened without a maintainer's approval in the pull
  request.** The one built-in skip: an `#[ignore]`d end-to-end journey skips, loudly, and passes
  when `wezterm`, `wezterm-mux-server` or `/bin/zsh` is missing; `AGENTLEMANCER_E2E_REQUIRE=1` turns
  that skip into a failure, and the Docker image sets it. The live arms likewise skip without
  `AGENTLEMANCER_E2E_LOCAL_MODEL`.
- **Tests are isolated**: independent state per test, own temp directories, safe under
  `cargo test`'s default parallelism. No test touches the real `~/.claude`, the real opencode DB,
  or the running WezTerm.
- **Tests wait on state, never on time**: no `sleep`, no fixed timeouts as synchronization. The
  pure core makes this nearly free — a poll tick is data a test simply feeds in. Only tests that
  spawn real processes wait on observable state, with generous *failure* deadlines only as a
  last-resort hang guard.

## Working practices

- **Which wins.** ADRs record decisions; the code implements them; descriptive documents
  (`README.md`, `docs/*`, `CONTEXT.md`, `docs/ARCHITECTURE.md`) describe the code. If the code
  contradicts an accepted ADR, the code has a bug. If a descriptive document contradicts the code,
  fix the document. Any document may be stale: verify it against the code before acting on it, and
  fix the divergence in the same change.
- **Other programs' internals are re-verified, not remembered.** Facts about Claude Code and
  opencode file formats (researched 2026-08) and omp's (measured for ADR-0028, 2026-10) rot; when an
  assumption fails, treat it as expected drift — surface it and update the adapter, never patch
  around it silently.

### Lints & enforcement
- Workspace-level `[lints]`: `unsafe_code = "forbid"`, `missing_docs = "warn"`; warnings are
  errors in CI.
- **Warnings are fixed immediately** — build, test, clippy, or doc — in the change that surfaces
  them. Never accumulated, deferred, or suppressed to get a build through.
- **The lint and format configuration is frozen**: default `rustfmt`, and the committed workspace
  clippy set — pedantic on. Every suppression is `#[expect(lint, reason = "…")]`, so it reports
  when it goes stale; the `allow_attributes` and `allow_attributes_without_reason` lints enforce
  this. A plain `#[allow]` stays only where no `expect` can be fulfilled in every build, with its
  own reason and its own `expect(clippy::allow_attributes)` (the comment above `[workspace.lints]`
  in the workspace `Cargo.toml` says the same). Changing the configuration, or adding any new
  suppression, requires a maintainer's approval in the pull request and a written reason at the
  site. The committed set may only ever be tightened without approval, never loosened.
