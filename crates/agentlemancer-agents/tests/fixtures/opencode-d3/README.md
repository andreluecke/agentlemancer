# opencode 1.18.29 desk capture D3 — Arc 21 slice 2 (#9 and the two state fixes)

Byte copies of Arc 21's native opencode capture: `opencode.db`
(opencode's own database after the last step: the driven root `ses_e44b67af1ffeEFt7vK11pfocuU`, its 7
descendants by `parent_id`, the empty fork `…nTCbV2` and the whole-session fork `…Mi3q1t`),
`bus.jsonl` (every Bus event the capture's recorder saw, `t_ms` on opencode's own clock) and
`events/opencode-ses_e44b67af1ffeEFt7vK11pfocuU.jsonl` (agentlemancer's event log as the installed TUI
plugin `tui-v3` wrote it, 66 lines). The originals, with a README on how the three runs were made
and cut and a `DIGESTS.txt` holding the same digests, are kept in the maintainers' private process
records; tests never read them. What was done and observed is desk capture **D3** (O1–O12 and the
independent tables).

What the tests use (ADR-0049):
- the turn table O3, the descendants O4, the held dialogs and the aborts — the opencode recipe;
- the event log's lines 56–58 (s16b: an ask left pending by an abort, answered after the turn) and
  lines 48–50 (s15: the background child) — the two state fixes, with `bus.jsonl` replayed through
  the TUI plugin under node.

A test that opens `opencode.db` copies it into its own temp dir first: SQLite may write a `-shm` file
beside a WAL database it reads (ADR-0049's ruling of 2026-10-29), and nothing may be written here.
ABSENT from D3 and never synthesized as native evidence: retry/backoff, a crash (an assistant without
`completed`), a doom-loop ask, plan approval, auto-compaction, a background child's ask or abort, an
"always" answer, an imported pre-migration Session.

## Digests (sha256)

| file | sha256 |
|---|---|
| `bus.jsonl` | `29fca93abdc8692f9ca68c3402e8f92bc45348067493493b02e06530cc6e0323` |
| `events/opencode-ses_e44b67af1ffeEFt7vK11pfocuU.jsonl` | `2996797c94defa986d7ce8c33c0261b765f27b50cbc06acefeedbaf1da33b3a4` |
| `opencode.db` | `e2e632e0ef2d597319d9c28ac2150a6f0182eb3e2562b58ad8c3834f13331d13` |
