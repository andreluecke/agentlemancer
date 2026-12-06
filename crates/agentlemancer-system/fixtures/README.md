# Fixtures

Captured output of the programs `agentlemancer-system` shells out to, committed so the pure
parsers have a specification that does not require the real program to be installed, running,
or in any particular state (PRINCIPLES.md "Testing": no test touches the running WezTerm or
the real process table).

- `wezterm/list.json` — `wezterm cli list --format json`, captured from wezterm
  `20240203-110809-5046fc22` and then rewritten with fictional hosts and paths. It carries,
  deliberately, every shape the parser must survive: panes across three OS windows, a pane
  with `"tty_name": null` and one with `""`, a pane with `"cwd": null`, a cwd whose path is
  percent-encoded UTF-8 with a space, a host spelled in a different case, a cwd on a remote
  host, and a field this agentlemancer does not know (`progress`) that must be ignored rather
  than rejected (Hyrum's Law: wezterm adds fields).
- `wezterm/list_empty.json` — a mux with no panes. A positive claim, not a failure.
- `ps/macos_ttys004.txt` — `ps -t ttys004 -o pid=,ucomm=` on macOS 15: the pid column is
  right-aligned and the command column is right-*padded* to 16 and truncated there.
- `ps/linux_pts3.txt` — the same invocation on Linux (procps-ng): the command column is not
  padded, and `comm` is truncated at 15.
- `ps/macos_p10k_idle.txt` — **the shape that broke the first costless predicate** (`ADR-0017`,
  B1/D9): `ps -t <tty> -o pid=,ucomm=,args=` on an **idle** pane of the author's own machine,
  2026-08-15, running a powerlevel10k `zsh`. Four `zsh` processes and one
  `gitstatusd-darwi` — the kernel's own sixteen-byte truncation of `gitstatusd-darwin-arm64`.
  Every idle `WezTerm` pane on that machine looked like this, which is why "exactly one command,
  and it is a shell" could never fire. Kept as captured (pids renumbered, home path made
  fictional) rather than reduced, because what makes it worth having is that it is a record of
  what was actually there.
- `ps/empty.txt` — a tty with no processes attached. Absence is data, not an error.

Malformed variants are written inline in the tests rather than committed here: each is one
line, and the assertion is easier to read next to the string that provokes it.
