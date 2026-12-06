# Claude Code 2.1.312 desk capture D5 — Arc 21 slice 2 (#9: the reach-back classifier)

Byte copies of `projects/`, `hooks.jsonl` and `driver.jsonl` from Arc 21's native Claude Code
deferrals capture (the originals, with a README on how the nine sessions were made and cut and a
`DIGESTS.txt` holding the same digests, are kept in the maintainers' private process records; tests
never read them). What was done and observed is desk capture **D5** (B1–B4, O1–O12).

What the tests use (Rule Ta, ADR-0049):

| session (main transcript) | shape | the aggregates D5 names (main-transcript line: durationMs) |
|---|---|---|
| `-work-arc21-capture-scratch-workflow/874c6345-…` (W) | workflow, two runs | l.78: 165087, l.120: 303394 (per-turn records l.36, 44, 94, 101, 109 carry `pendingWorkflowCount: 1`) |
| `-work-arc21-capture-scratch-swarm/d08a7da3-…` (S) | swarm (agent teams, in-process) | l.91: 157664 (written mid-turn, no pending field anywhere) |
| `-work-arc21-capture-scratch-detach/3f7dbd35-…` (X) | detached WebFetch | l.78: 75518 (closes the result's notification turn), l.107: 17491 (written outside any turn, at Esc) |
| `-work-arc21-capture-scratch-gate-a/f9dfb13e-…` (Ga) | gate (a), no PostToolUse | l.71: 72513 |
| `-work-arc21-capture-scratch-gate-b/04b5a9fc-…` (Gb) | gate (b), unmatched PostToolUse: not detached | none (l.65 is the queued PONG's own turn) |
| `-work-arc21-capture-scratch-gate-c/311596fa-…` (Gc) | gate (c), `Bash` matcher | l.72: 66078 |
| `-work-arc21-capture-scratch-gate-d/9698b5a4-…` (Gd) | gate (d), the hotfix matcher | l.71: 71089 |
| `-work-arc21-capture-scratch-gate-dm/168d6ba2-…` (Gdm) | the hotfix matcher, an MCP tool | none |
| `-work-arc21-capture-scratch-gate-f/452e1204-…` (Gf) | gate (f), an invalid matcher | l.71: 65793 |

`hooks.jsonl` holds every hook payload of the nine sessions exactly as received
(`{"recv_ns", "argv1", "pid", "raw"}`); `raw` is Claude Code's payload, not an agentlemancer event-log
line. Constructed inputs built from these bytes say they are constructed. ABSENT from D5 and never
synthesized as native evidence here: a swarm record outside a turn, a WebSearch detach, a detached call
ended by its ceiling, a workflow and a background agent pending together.

## Digests (sha256)

**Redacted, 2026-12-03.** Claude Code writes its own system prompt and tool definitions into the
transcript (`api-request-shape` records and the `prompt_snapshot`, tool-listing and reminder
`attachment` records). That text is Anthropic's, so every string value inside those records was
replaced by `x`s of the same byte length; keys, structure, record order and every byte offset are
unchanged, and agentlemancer reads none of that text. The transcripts' digests below are the
redacted bytes (the private originals' `DIGESTS.txt` holds the unredacted ones).

| file | sha256 |
|---|---|
| `driver.jsonl` | `4c4456136bd124bebdba03b7e43e1baaf447dd4f7eab504e9291ba1d137d896b` |
| `hooks.jsonl` | `5191f2be2d350cd3b7132693a54ce9f1acb8843e8512436ddbcd7051330eed05` |
| `projects/-work-arc21-capture-scratch-detach/3f7dbd35-3215-4513-ba38-32fce580b3c3.jsonl` | `93ef6707bf0a643120a43d4b642461fb066584ef9bbfe6494c43995ce3d8607d` |
| `projects/-work-arc21-capture-scratch-gate-a/f9dfb13e-1bd7-4838-9dc9-9351cfad314d.jsonl` | `e58c7d5dcff4bdf5761b7a8fb65d02498253c5c992accf2356899f9c13d4cac9` |
| `projects/-work-arc21-capture-scratch-gate-b/04b5a9fc-faf1-49b5-8f4d-670f448467a6.jsonl` | `af2d4bc7ac97ac1cb73387b4cb58791be2ec30c0c225524e2ea8f791c225937f` |
| `projects/-work-arc21-capture-scratch-gate-c/311596fa-fcba-4f12-b0fc-ea66957dc012.jsonl` | `32fcf8e4d2faf52b10fb66c70d2934995ad74a531743f583c9d0b59b58bbae4f` |
| `projects/-work-arc21-capture-scratch-gate-d/9698b5a4-7169-42f3-aa9b-b9ba2a2fa9b4.jsonl` | `ce36d6cdf14863950ae955f1d79f258f5c881fa3dac803b47b2aca6caa0a595f` |
| `projects/-work-arc21-capture-scratch-gate-dm/168d6ba2-b1bd-4e63-a4ce-986b6d988ec8.jsonl` | `a2797fce453ac6d9f6e949ca943d31433c2186308762fee019baff1172aab4a2` |
| `projects/-work-arc21-capture-scratch-gate-f/452e1204-f0e6-462b-8627-4d30c8de5c76.jsonl` | `edae08fd1483546231849c4c11aefa8ef51438b1cae8850efc14757e40eb0f9d` |
| `projects/-work-arc21-capture-scratch-swarm/d08a7da3-c037-48b5-b853-691cd13ec9eb.jsonl` | `db55bd876cc6feb8c65ba8774d5c3a82abb732feec0edb250284dad43eb5c481` |
| `projects/-work-arc21-capture-scratch-swarm/d08a7da3-c037-48b5-b853-691cd13ec9eb/subagents/agent-asleeper-84c5a4fc1c51da50.jsonl` | `cf525eb452798c23f894dbc2df70884aa66ba81e305f7d800b2d25a70e6afc4b` |
| `projects/-work-arc21-capture-scratch-swarm/d08a7da3-c037-48b5-b853-691cd13ec9eb/subagents/agent-asleeper-84c5a4fc1c51da50.meta.json` | `e409a19805ca1bcaabcc1c13f53d098a1525bad17e5f466eefc80f54723a0e17` |
| `projects/-work-arc21-capture-scratch-workflow/874c6345-2afe-481a-8412-c9cbfc412216.jsonl` | `9c947a779d68862af1d9b7f5d259a9686a517e83ca946e87c08dcc732bbc2f3b` |
| `projects/-work-arc21-capture-scratch-workflow/874c6345-2afe-481a-8412-c9cbfc412216/subagents/workflows/wf_1714defd-34b/agent-a8bf0f7bbd9180a3b.jsonl` | `bbec80fe85055c6bd06d1e18c344dcd5a4814eac8853fdf99d38e703ce026ed9` |
| `projects/-work-arc21-capture-scratch-workflow/874c6345-2afe-481a-8412-c9cbfc412216/subagents/workflows/wf_1714defd-34b/agent-a8bf0f7bbd9180a3b.meta.json` | `efe0d093cfcb8d9350f0a14d0ede95fd489e3016e92a4068902383bddb3a1601` |
| `projects/-work-arc21-capture-scratch-workflow/874c6345-2afe-481a-8412-c9cbfc412216/subagents/workflows/wf_1714defd-34b/journal.jsonl` | `a28300e113f0317969383e91ea7ca8a4d037f2f8985e94f93db24069165968be` |
| `projects/-work-arc21-capture-scratch-workflow/874c6345-2afe-481a-8412-c9cbfc412216/subagents/workflows/wf_f38661f0-959/agent-aff343ab2b59cfacb.jsonl` | `8f6cd9827278a2fed7cf6dc02c078ed5a6280336ff6832b7e34af682e9b7a336` |
| `projects/-work-arc21-capture-scratch-workflow/874c6345-2afe-481a-8412-c9cbfc412216/subagents/workflows/wf_f38661f0-959/agent-aff343ab2b59cfacb.meta.json` | `efe0d093cfcb8d9350f0a14d0ede95fd489e3016e92a4068902383bddb3a1601` |
| `projects/-work-arc21-capture-scratch-workflow/874c6345-2afe-481a-8412-c9cbfc412216/subagents/workflows/wf_f38661f0-959/journal.jsonl` | `3cb2cb144d72d14dc0d6b60136ac38eb08aecf503af6b4d11741ad05678d3931` |
| `projects/-work-arc21-capture-scratch-workflow/874c6345-2afe-481a-8412-c9cbfc412216/workflows/scripts/arc21-sleep-wf_1714defd-34b.js` | `3d18fdff91f66a39b504c63a9cb6fa28bcf9b296a8728ca4d6d9d4c87670f4ae` |
| `projects/-work-arc21-capture-scratch-workflow/874c6345-2afe-481a-8412-c9cbfc412216/workflows/scripts/arc21-sleep-wf_f38661f0-959.js` | `3d18fdff91f66a39b504c63a9cb6fa28bcf9b296a8728ca4d6d9d4c87670f4ae` |
