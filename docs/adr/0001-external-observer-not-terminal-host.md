# ADR-0001: agentlemancer observes WezTerm from outside; it never hosts terminals

**Status**: Accepted

The two closest prior-art tools (herdr, cmux) are terminal *hosts*: they own every agent's PTY, which is what makes their zero-config detection possible. agentlemancer deliberately takes the other position — it is a standalone TUI running in an ordinary WezTerm pane, observing sibling panes via `wezterm cli` (`list`, `activate-pane`, `spawn`, `get-text`) and the agents' own on-disk state. The user keeps their real terminal, their real multiplexer, and their existing workflow; agentlemancer can be killed or absent with zero effect on running agents.

## Consequences

- Detection and state must come from outside the PTY: polling `wezterm cli list` (~1s), tty-based process inspection, agents' on-disk session state, and hooks (see ADR-0002). No screen-buffer ownership, no wrapper that must stay alive.
- Cross-OS-window pane focus is limited by WezTerm's CLI (it cannot raise another macOS window — wezterm/wezterm#3542); Jump degrades to best-effort there. A Lua bridge in `.wezterm.lua` is a possible future opt-in fix.
- WezTerm has no CLI event subscription, so agentlemancer polls; this is a accepted cost of not owning the mux.
