# ADR-0060: The short binary is `gentle`

**Status**: Accepted
**Date**: 2026-11-16
**Supersedes**: ADR-0047's short-binary row (`gent`, `gent-qa`, `GENT_QA_*`). The project name, the long
binary `agentlemancer`, the crates, the environment variables `AGENTLEMANCER_*` and every directory stay.

## Context

ADR-0047 named the short binary `gent`, clipped from one of the name's four readings. The operator
asked for the reading itself: **gentle**, which is the prime directive (do no harm to the observed)
and which a person types as easily as a clipped one.

## Decision

| Was | Is |
|---|---|
| `gent` (short binary, `crates/agentlemancer/src/bin/gent.rs`) | `gentle` (`src/bin/gentle.rs`) |
| `gent-qa` (the e2e playground's fixture binary) | `gentle-qa` |
| `GENT_QA_*` (the playground's environment) | `GENTLE_QA_*` |
| the `@gent` stdout shape the Spell tests prove inert | `@gentle` |

ADR-0047's policy holds: no former name is recognised anywhere. A reporter command line or a
generated plugin whose first word is `gent` is no longer one of this build's binary names
(`agentlemancer_agents::hook`, `paths::is_current_bin_name`); `agentlemancer integration install`
replaces it as before, because every command line agentlemancer has written carries
`--events-root`.

## Consequences

- Code, tests, `README.md`, `AGENTS.md`, `CLAUDE.md`, `CONTEXT.md`, the living documents in `docs/`
  (`ARCHITECTURE.md`, `PRINCIPLES.md`, `QA.md`, `wezterm.md`) and `docs/acceptance/`
  read `gentle`.
- Unlike ADR-0047's sweep, the records keep the name they were written under: ADRs 0001–0059 and
  the process records. The process records hold measured captures and their checksums, which a
  rename would falsify; in any of these, `gent` means `gentle`.
- An operator machine migrates by hand: an Integration installed by `gent` names
  `target/release/gent`, which a later build no longer produces but does not delete — reinstall
  the Integrations, then remove the stale `target/release/gent` and repoint `~/.local/bin` and the
  WezTerm launcher at `gentle`.
