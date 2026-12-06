# ADR-0003: Three ports, a pure reconcile core, and effects as data

**Status**: Accepted; amended 2026-12-03

> 2026-08-12: "Agent Program"/"program" is now the **Harness**, and "Group" is now the **Crypt** (`ADR-0014`, CONTEXT.md). This record's body is left as written.

> 2026-12-03: nine ports exist today (`ADR-0020`, `ADR-0028`, `ADR-0042`, `ADR-0043`, `ADR-0049`, `ADR-0056`, `ADR-0059`). `OpenFileProbe` joins the three that vary by external implementation; the four git writes (`WorktreeRemover`, `WorktreePruner`, `WorktreeCreator`, `BranchDeleter`) earn their seams from their blast radius, and `LedgerReader` earns its from `ADR-0049`. See `docs/ARCHITECTURE.md` "Dependency strategy". This record's body is left as written.

The workspace is cut as ports-and-adapters around a pure core (full contract:
`docs/ARCHITECTURE.md`). Exactly three ports exist, grouped by what genuinely varies —
`Mux` (how we talk to WezTerm; the Lua bridge is a named future second production adapter),
`ProcessInspector` (varies with the OS), and `AgentProgramAdapter` (the program; its
hostile files are temp-dir-substituted *inside* each adapter, no filesystem port).
Everything else is concrete with local substitution: own data dir, event log, state.json,
git (`RepoProbe`), the terminal (ratatui's existing Backend seam). The clock is data, not
a port — the shell stamps `Timestamp`s, the core computes freshness purely. All state
derivation is one pure fold (`reconcile` over a `TickSnapshot` plus a pure, order-tolerant
`FoldedEvents` accumulator); all action policy is one pure, infallible `plan` returning
`Do`/`NeedsConfirm`/`Refuse` as data; the shell's `execute` interprets `Command`s with the
invariant that every command yields exactly one reported outcome (No Silent Failures made
structural). Chosen 2026-08-07 by a design-it-twice pass: four independent designs were
produced under different constraints and compared on depth, locality, and seam placement;
this is the ports-and-adapters candidate plus two grafts (`FoldedEvents` and the
one-outcome invariant) from the Elm-shaped candidate.

## Considered options

- **Minimal-interface design**: one `Host` port bundling wezterm + ps + git behind three
  methods. Rejected: groups by technology (shell-out) rather than by what varies — a git
  concern and a WezTerm concern would share one seam and one mock, and the Lua-bridge
  future would force a split anyway.
- **Signal-vocabulary design**: every evidence source translated into one program-agnostic
  `Signal` language; `AgentProgramId` as an open string so third-party programs never touch
  persisted schemas. Rejected: the string id trades away the exhaustive-match guarantee the
  Rust standards mandate, and it pre-builds for third-party Agent Programs, which are
  deferred by name (YAGNI, With a Seam Test). The documentation habit it proposed — naming
  where each deferred feature lands — was kept (`docs/PRINCIPLES.md` "YAGNI, With a Seam Test").
- **Elm-shaped design**: `Model`/`Msg`/`Command`/`update` as one deep module with a
  trivial main loop and zero-wiring tests. Rejected as the skeleton for its own flagged
  risk — `update` concentrates keys, confirmations, tracking, and derivation dispatch into
  one god-module-gravity task, the worst shape for one-module-per-implementer fan-out
  (Module Boundaries Are Task Boundaries). Its two best ideas were grafted instead.
