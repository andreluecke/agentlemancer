# ADR-0027: Publication readiness

**Status**: Accepted; amended 2026-09-13 and 2026-12-02
**Date**: 2026-09-13

## Decision

agentlemancer is published under the operator's own name. Existing author identity, immutable history,
commit SHAs, citations, and the full process record remain intact. Tree content uses stable
synthetic fixture identifiers where machine identity is unnecessary.

agentlemancer is licensed Apache-2.0. The explicit patent grant is the deciding protection, and the
licence is compatible with possible future reuse from Apache-2.0 herdr when attribution is kept.
This arc does not copy herdr material. cmux remains GPL and permanently read-for-ideas-only.

Topocraft-rs derivation is established: `scripts/decision-tree-lint.mjs` is vendored and the arcs'
topology YAML set, now kept in the maintainers' private process records, is adapted from
topocraft's shipped set. The material is taken under
topocraft-rs's Apache-2.0 option and attributed in the root `NOTICE`; the root `LICENSE` supplies
the licence text. The operator attests that no cmux or herdr code or assets were copied. Arc 11's
bounded exact-byte and deterministic bidirectional spot-check census found no contradictory
cmux/herdr code or asset match; the generic `CLAUDE.md -> AGENTS.md` symlink metadata match is not
code or an asset. This is operator attestation plus bounded measurement, not proof of universal
absence.

**How far the measurement reaches, and why we know** (added 2026-09-13 after the fix run; the
arc's most useful finding and the reason the census carries positive controls at all). The census
was first built with no demonstrated ability to fail. Adding known-positive controls immediately
showed it was blind to five derivations this project KNOWS it has: the Arc 8 and Arc 9 topologies
are adapted from topocraft — their own headers say so — and exact-fragment matching found nothing
in them, because several generations of rewriting leave no exact fragment behind. `detect_topology`
was then added to reach adapted structure, and it does, scoring 0.879 for Arc 1 down to 0.535 for
Arc 9, monotone with lineage distance.

The consequence for the cmux/herdr conclusion is the part worth recording. `detect_topology`
compares YAML declaration sequences and **cannot apply to cmux or herdr**, whose material is Swift,
TypeScript and Rust. So that negative still rests on exact-fragment and selected-window matching —
the method these controls prove can miss a rewritten derivation. The census therefore establishes
**no verbatim copying**, not **no derivation**; the gap between the two is held by the operator's
attestation alone, which is honest evidence but not a measurement. A green census must not be read
as corroborating it further. `detect_topology`'s 0.35 threshold is also calibrated against a single
synthetic negative, so a near-threshold match is a prompt to look, not a finding.

The general lesson, which outlives this arc: **a detector that has never been shown capable of
failing cannot support a negative conclusion.** Building the controls cost one fix-run lap and
changed what this repository is entitled to claim about its own provenance.

Gitleaks 8.30.1 blocks CI in both full-history and working-tree modes. Cargo-audit 0.22.2 and
cargo-deny 0.20.2 report independently and non-blockingly in CI, because a red gate the operator
did not cause would train them to ignore red. Local mechanical acceptance remains stricter:
`cargo deny --locked check` must pass and audit may report only the three accepted warnings.

RUSTSEC-2024-0436, RUSTSEC-2026-0002, and RUSTSEC-2026-0253 are accepted only before 2026-10-13 at
00:00 UTC. cargo-deny 0.20.2 has no native calendar expiry, so an executable Python check validates
the exact IDs, reason prefix, owner, remedy, and date before the local deny gate; CI reports the
same check non-blockingly. Arc 12 owns the ratatui bump and its crossterm consequences as the remedy.

## Consequences

The licence is declared once in root workspace metadata and inherited by all eight crates.
Dependency licence policy admits only measured permissive branches and all obligations of combined
expressions. Scanner configuration and versions are committed and reproducible.

Publication itself remains an operator-only choice. Repository metadata, seed-branch deletion, the
human cold read, exact-main CI verification, and any visibility change remain explicit operator
steps; this decision does not claim they were executed.

## Amendment — 2026-09-13, Arc 12: what the gate is scanned against

Arc 12 discharged all three accepted advisories by the remedy this decision named. ratatui
0.29 → 0.30.2 removes `paste` from the graph entirely and moves `lru` to 0.18.4, past the patched
floors of both RUSTSEC-2026-0002 (≥0.16.3) and RUSTSEC-2026-0253 (≥0.18.2). `deny.toml`'s `ignore`
list is empty and `cargo audit` reports 0 vulnerabilities and 0 warnings.

Two parts of this decision needed changing, and both were changed rather than quietly outgrown.

**The scan is now scoped to the build graph.** ratatui 0.30 declares its alternate backends
(`termina`, `termwiz`) as optional dependencies. They compile on no supported target, but
`Cargo.lock` records them regardless — **78 crates that are never built**, against a real build
graph that grows only 95 → 109. Both scanners read the lockfile, so those 78 would have entered
the blocking gate's view. `deny.toml` now names explicit `graph.targets` (linux-gnu and both macOS
arches) and sets `all-features = false`.

The reasoning is the same one this ADR already used to make audit and deny non-blocking in CI: a
gate that goes red for something the team did not cause, and cannot ship a fix for, trains people
to ignore red. An advisory against a backend we do not compile is exactly that. `cargo audit`
deliberately keeps the whole-lockfile view, because it reports without gating — the wide view
informs, the narrow view decides.

The narrowing was verified non-vacuous before being trusted: with it in place, emptying the
licence allow-list still turns `cargo deny check licenses` red, and banning `lru` still turns
`cargo deny check bans` red through `ratatui-core`.

**The expiry gate would have broken on its own success.** As written it asserted exactly three
acceptances by name, so discharging them turned the step red — visibly, though it carries
`continue-on-error` and so never blocked the job. It now knows no advisory id, and instead holds
whatever is accepted to a shape that expires: exactly `{id, reason}`, a reason reading
`expires=YYYY-MM-DD; remedy=...; owner=...; <why>`, a date in the future and within 120 days, no
repeated ids. An empty list passes, which is the healthy state rather than a bypass.

It was rehearsed against seven inputs, five of which must fail, before being committed — this
ADR's own finding that a detector never shown capable of failing cannot support a conclusion,
turned on the detector this ADR shipped.

**What this amendment does not claim.** The e2e journey J15 (`spells.rs`) does not complete in the
Docker gate. It was measured hanging identically on pre-bump code, so it is not a consequence of
the migration; it is recorded as an open defect, not as a passing gate.

## Amendment — 2026-12-02: a fresh history, the process records private

The Decision above kept the immutable history, its SHAs and the full process record. Before
publication that changed, by the operator's ruling:

- **The public repository starts from one fresh root commit.** The repository whose history this
  ADR describes is renamed and kept private as the archive; the public one is new. The old history
  holds an outside contributor's pull-request ref, a tag of the tool's former name, and issues
  that name the development machines, none of which a rewrite of `main` alone removes.
- **The process records left the product.** The arcs' intents, rulings, designs, reviews,
  measurements and topologies (`topo/`), the roadmap, the shipped history, the implementation log,
  the implementer briefs and the reviews moved to a private sibling repository that topocraft runs
  read as their notes. Citations of them in code and documents were rewritten to the ADRs, or to
  the fact itself. The factory's own tooling went with them: the vendored
  `scripts/decision-tree-lint.mjs`, `scripts/test_integrity.py` and the worker image's
  Dockerfile. One topocraft-derived file remains in the product: `docs/PRINCIPLES.md`, adapted
  from topocraft-rs's `dev/PRINCIPLES.md`, so `NOTICE` attributes topocraft-rs for it alongside
  herdr (corrected 2026-12-03; this sentence first said no topocraft-derived material remained).
- **The identity census scans every tracked file** (`scripts/identity_census.py`): the exemption
  list that held the long-form history is gone, and CI refuses any tracked `.arc/`, where factory
  runs write their records.

The licence, herdr's attribution in `NOTICE`, the dependency policy and the gates are unchanged.

## Evidence

- Arc 11's provenance census report from the rework run `aab0f438` (current; supersedes the build
  run `c0fe0705`'s, which predates the positive controls) and its front-door answer key, both kept
  in the maintainers' private process records
- `.gitleaks.toml`, `deny.toml`, `LICENSE`, and `NOTICE`
