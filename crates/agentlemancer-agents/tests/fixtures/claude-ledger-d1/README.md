# Claude Code 2.1.312 desk capture D1 — Arc 21 slice 1 (#10)

Byte copies of the `projects/` folder of Arc 21's native Claude Code cut (the originals, with a
README on how the session was made and cut, are kept in the maintainers' private process records;
tests never read them): these are the bytes `tests/claude_ledger.rs` (T10.1, T10.2) and
`crates/agentlemancer/tests/ledger_doctor.rs` read. What was done and observed is desk capture
**D1** (observations O3–O7), summarized below.

**Redacted, 2026-12-03.** Claude Code writes its own system prompt and tool definitions into the
transcript (`api-request-shape` records and the `prompt_snapshot`, tool-listing and reminder
`attachment` records). That text is Anthropic's, so every string value inside those records was
replaced by `x`s of the same byte length; keys, structure, record order and every byte offset are
unchanged, and agentlemancer reads none of that text. The three transcripts' digests below are the
redacted bytes; the other files are byte copies.

| file | sha256 |
|---|---|
| `projects/-work-arc21-capture-scratch/58b6b221-d9b7-406c-ba3c-27b156b94c28.jsonl` (247 lines) | `f15c4a70b0550b834a9d43fdeb6afcb06d56d2f183d63615498a4d19383bc4c9` |
| `…/58b6b221-…/subagents/agent-a392da5ef54eec36a.jsonl` (s06's background agent) | `71e012e8a6193539801a8ea604b0eef1983555ba441d23938133588543361289` |
| `…/58b6b221-…/subagents/agent-a392da5ef54eec36a.meta.json` | `a171ac87a3c2ac546bd8d8bccfaae14acf1510a170b780451b18e002b4a2762c` |
| `…/58b6b221-…/subagents/agent-af0d81e66219047c6.jsonl` (s08's background agent) | `9ef44b80d66508977d6c1da05aa5cf448ea9f12f5b69051c1f45540ccd3b2030` |
| `…/58b6b221-…/subagents/agent-af0d81e66219047c6.meta.json` | `77a6677a3c2c3442245e8ce098f092346ef8ba0e11398693448e76622caece95` |
| `hooks.jsonl` (93 lines; Arc 21 slice 2) | `f1b1db03decd76305de7c819af457b9ccf8e99e9e3820119eadb56cfd597d727` |
| `driver.jsonl` (92 lines; Arc 21 slice 2) | `53671ae2fc5d109f5b547b04c092487bd3a75c28df9397497fdacf663ef17898` |

The Session's `cwd` is `/work/arc21-capture/scratch`. Slice 1 copied only the transcripts. Slice 2
(T9.2/T9.5) adds `hooks.jsonl` — every hook payload exactly as Claude Code 2.1.312
sent it, `{"recv_ns", "argv1", "pid", "raw"}` — and `driver.jsonl`, the driver's own clock, both
byte copies from the same native capture. `raw` is Claude Code's payload, **not** an
agentlemancer event-log line: a test that needs event-log lines builds them from it and says so.
Not copied: the capture tools.

## The D1 steps these bytes cover (transcript line counts after each step)

Every step's file is a byte prefix of the final one, so a test reads a step by taking the first
`n` lines.

| step | what | lines | `turn_duration` records (line: durationMs) |
|---|---|---|---|
| s01 | one allowed Bash tool | 36 | 36: 16105 |
| s02 | `false`, then `sleep 5` | 51 | 51: 15033 |
| s03 | `touch` → a permission dialog held 20.0 s | 67 | 63: 7906 (the dialog paused out, O3) |
| s04 | AskUserQuestion held 15.0 s | 80 | 80: 6414 (paused out, O3) |
| s05 | `sleep 20`, a prompt typed 6 s in: **merged** into the running turn | 96 | 96: 28765 |
| s05b | a text reply, a prompt typed 4 s in: **dequeued**, its own turn | 118 | 106: 21936, 118: 2153 |
| s06 | an Agent call the model backgrounded | 130 | 130: 19955 `pendingBackgroundAgentCount: 1` |
| s07 | a human turn while that agent was pending; its notification turn | 152 | **141: 28346 — the aggregate** (O5), 148: 3042 |
| s08a–e | a background agent, two human turns while pending, its notifications | 203 | 164: 10967, 171: 1687, 179: 1413 (each pending 1), **188: 42205 — the aggregate**, 203: 2175 |
| s09a–c | a background shell, a human turn while pending, its notification (O6) | 236 | 215: 5218, 223: 1121, 236: 1769 — no pending count, no aggregate |
| s10 | `sleep 20` interrupted with Esc after 5 s (O7) | 243 | none |
| s11 | `/exit` | 247 | none |

Σ of the 18 records: 216 210 ms. The two aggregates (lines 141 and 188) total 70 551 ms; each
reaches back with `timestamp − durationMs` to the start of the first record of the pending run
before it (line 130's, line 164's) — to the millisecond in this capture — and so overlaps every
record in between. Σ without them: **145 659 ms** over 16 records (the S1 anchor).

Absent from these bytes (never treated as observed): `pendingWorkflowCount`/workflows, swarm and
detached-tool deferral, a foreground Agent call, StopFailure, compaction, fork and resume, a
permission dialog inside a subagent.
