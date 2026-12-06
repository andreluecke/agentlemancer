# claude-2.1.312-interrupt

`denied-interrupt-tail.jsonl` — Claude Code 2.1.312's transcript after a permission dialog the
operator dismissed with Escape, cut from the operator's desk capture C7 case `cc2F6`
(2026-11-12, LOCAL model, private sandbox; the original capture is kept in the maintainers' private
process records). Arc 22 slice 2, finding F-C.

What it shows: the rejected `tool_result` (`toolDenialKind: user-rejected`), then the `user` record
whose only content block is the text `[Request interrupted by user]` — **without** ` for tool use` —
then `system` `turn_duration`, then `cost-state`, `last-prompt`, `cost-state`. No Stop hook fired.

Sanitized: the sandbox's absolute folder replaced by `/work/c7-cc2f6`; records 5–38 (attachments,
`api-request*` blobs, the first assistant messages) dropped, so the first line is the user prompt
(which carries the `cwd`) and the rest is the tail. Every other byte is Claude Code's own.

Read by `crates/agentlemancer-agents/tests/claude_code.rs`
(`the_measured_bare_interrupt_ending_yields_one_refusal_signal_stamped_by_its_record`).
