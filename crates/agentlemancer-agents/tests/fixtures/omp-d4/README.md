# omp 18.18.0 desk capture D4 — Arc 21 slice 2 (#9 and continuity C6)

Byte copies of Arc 21's native omp capture: `sessions/`
(P = `2026-11-08T13-10-33-963Z_01a1bb48-34eb-…`, its folder holding `__advisor.jsonl` and the
subagent `Sleeper.jsonl`; F = `2026-11-08T13-28-53-128Z_01a1bb58-fa88-…`, P's `/fork`, whose folder
holds omp's copies of both plus the fork advisor's own records), `steps/s04b-ask-timed/<P's file name>` (P as
it was at step s04b, **before** omp rewrote the whole file — the C6 fixture) and `driver.jsonl` (the
driver's own clock). The originals, with a README on how the session was made and cut and a
`DIGESTS.txt` holding the same digests, are kept in the maintainers' private process records; the
digests match except the two `Sleeper.jsonl` copies: their system prompt's kernel version
(`- OS: linux …`) was replaced by `7.2.14-generic`, same length, on 2026-11-17, so the fixture names no
machine. Tests never read the originals. What was done and observed is desk capture
**D4** (O1–O15 and the independent expected-interval tables).

What the tests use (ADR-0049): P's tree for the request sum and union (91 timed requests,
Σ 788176.866882… ms, union 584043.937469… ms, O1), the parallel tools (O4), the jobs (O6), the turn
ends (O8), the aborts (O10), the advisor (O12) and the fork's copies by record id (O14);
`steps/s04b-ask-timed/<P's file name>` then the final P for the rewrite (O9). The session headers' `cwd` is
`/work/arc21-capture/scratch`. ABSENT from D4 and never synthesized as native evidence: an `error`
assistant or retry, an orphan tool start, a synthetic user turn in a main file, nested subagents,
auto-compaction, permission deny or plan review.

## Digests (sha256)

| file | sha256 |
|---|---|
| `driver.jsonl` | `f4e19aba5ebc6bc7b379e0b3bc4bffa81f1b4f660c9a3c22575b562ca5d73847` |
| `sessions/--work-arc21-capture-scratch--/2026-11-08T13-10-33-963Z_01a1bb48-34eb-736e-8df4-691f2882bc5b.jsonl` | `5e1ce23924894d7e1df83b49ca425bb930aa94deb3b94f1aac418f8d2a4fe098` |
| `sessions/--work-arc21-capture-scratch--/2026-11-08T13-10-33-963Z_01a1bb48-34eb-736e-8df4-691f2882bc5b/Sleeper.jsonl` | `e692e984e1603457f6d30eea4b072e1c7cec76e32663404a28aa053d3b968540` |
| `sessions/--work-arc21-capture-scratch--/2026-11-08T13-10-33-963Z_01a1bb48-34eb-736e-8df4-691f2882bc5b/Sleeper.md` | `2fcb23b29269c35995c69dd6e44b88d713c6d0bf228260a3a307a4c002d67f5d` |
| `sessions/--work-arc21-capture-scratch--/2026-11-08T13-10-33-963Z_01a1bb48-34eb-736e-8df4-691f2882bc5b/__advisor.jsonl` | `84f0faeaf455ebd895eba844513ec9524cefe953a3b5efacbd47dca4e8656992` |
| `sessions/--work-arc21-capture-scratch--/2026-11-08T13-28-53-128Z_01a1bb58-fa88-75c3-ae09-1079a2d71a0e.jsonl` | `31fa5772c5552f14ebdd561bfab496d7058063dc4040cd931d4da76da3368528` |
| `sessions/--work-arc21-capture-scratch--/2026-11-08T13-28-53-128Z_01a1bb58-fa88-75c3-ae09-1079a2d71a0e/Sleeper.jsonl` | `e692e984e1603457f6d30eea4b072e1c7cec76e32663404a28aa053d3b968540` |
| `sessions/--work-arc21-capture-scratch--/2026-11-08T13-28-53-128Z_01a1bb58-fa88-75c3-ae09-1079a2d71a0e/Sleeper.md` | `2fcb23b29269c35995c69dd6e44b88d713c6d0bf228260a3a307a4c002d67f5d` |
| `sessions/--work-arc21-capture-scratch--/2026-11-08T13-28-53-128Z_01a1bb58-fa88-75c3-ae09-1079a2d71a0e/__advisor.jsonl` | `b2994cb30e4bf62f893d9a9618432c30537160115e7afea284de04a1208b5dd1` |
| `steps/s04b-ask-timed/2026-11-08T13-10-33-963Z_01a1bb48-34eb-736e-8df4-691f2882bc5b.jsonl` | `59d1b7199eef77b873602111e760f9567ef6368a8bb4b0bfa73cdbb15d7ff40e` |
