# ADR-0047: The name is `agentlemancer`, the short binary `gent`

**Status**: Accepted; its short binary `gent` superseded by [ADR-0060](0060-the-short-binary-is-gentle.md)
**Date**: 2026-10-26
**Supersedes**: ADR-0046 (`clankomancer`, `clm`), whose addendum's policy this keeps: one name,
no former name recognised anywhere.

## Context

ADR-0046 fixed what broke `agmancer` aloud — the clipped `ag-` — and the result failed on the
screen: read at a glance, `clankomancer` splits as *clanko·man·…* and the eye lands on
"Clankommando" before it finds `-mancer`. A name has to read one way on sight as well as aloud,
shorten to something harmless, and keep the friendly necromancer the tool has always been.

`agentlemancer` is `agmancer` with the clip undone and one letter more. It holds four readings,
each of them true of the tool: **agent** (what it keeps), **gentle** (the prime directive — do no
harm to the observed; Slay asks and is never forced), **gentleman** (the valet who looks after
them), and **-mancer** (the necromancer house, so the vocabulary stands). Read aloud it is
*"a gentleman, sir"*; the README says it uh-JEN-tl-mancer. Free on crates.io and GitHub on
2026-10-26.

## Decision

| Was | Is |
|---|---|
| `clankomancer` (project, long binary, crate prefix, module paths) | `agentlemancer` |
| `clm` (short binary), `clm-qa` | `gent`, `gent-qa` |
| `CLANKOMANCER_*`, `CLM_QA_*` (environment) | `AGENTLEMANCER_*`, `GENT_QA_*` |
| `~/.local/share/clankomancer`, `~/.config/clankomancer` | `~/.local/share/agentlemancer`, `~/.config/agentlemancer` |
| `clankomancer-bridge.lua`, `-- clankomancer bridge v4`, `clankomancer_focus` | `agentlemancer-bridge.lua`, `-- agentlemancer bridge v4`, `agentlemancer_focus` |
| `clankomancer-integration v4` / `tui-v3` / `omp-v3`, `plugins/clankomancer.js`, `extensions/clankomancer.js` | `agentlemancer-integration v4` / `tui-v3` / `omp-v3`, `plugins/agentlemancer.js`, `extensions/agentlemancer.js` |
| wire spelling `clankomancer.session.attached` | `agentlemancer.session.attached` |
| Spell header `# clankomancer:` | `# agentlemancer:` |

`gent` collides with nothing installed here or in the Arch package index; a template generator
of that name exists on crates.io, which is not a binary a user of this tool is likely to have.

Nothing of `clankomancer` is recognised, exactly as ADR-0046's addendum ruled for `agmancer`: the
repository is private, has one user, and that user reinstalls. Version numbers stay (a number is
history, not a name). The necromancer vocabulary is unchanged; *clanker* leaves the README, the
tagline and CONTEXT.md — the agent is called an agent.

## Consequences

- One scripted rename of crates, binaries, identifiers, environment and documents; ADRs
  0001–0045 and the process records read the current name.
  ADR-0046 keeps its text as the record of the name it gave; `docs/captures/` keeps its measured
  bytes.
- The operator's machine is migrated by hand: the data and config directories move, the four
  Integrations are reinstalled, the WezTerm launcher lines are repointed.
- The GitHub repository is renamed; the old URLs redirect. The checkout moves to
  `~/git/agentlemancer`.
