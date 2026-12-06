# ADR-0010: Every agent spawn runs through the user's login shell

**Status**: Accepted; amended 2026-11-12

> 2026-08-12: "Agent Program"/"program" is now the **Harness**, and "Group" is now the **Crypt** (`ADR-0014`, CONTEXT.md). This record's body is left as written.

Taken 2026-08-10, the same day the incident below happened. One decision, in two halves:

1. **Every agent-program spawn agentlemancer issues** — Summon and Resurrect, every `Placement`, both
   the Portal-rotation and the fallback paths — is wrapped as
   `/bin/zsh -l -i -c "exec '<program>' '<arg>'…"`, so the program is resolved by the same shell
   the user's own panes run, and then replaced by the agent.
2. **`[programs]` in `config.toml`** lets a user name the absolute path of either Agent Program
   instead, validated at startup. It changes *which* program is exec'd, never *how*.

## Context

### The incident

A Resurrect spawned `opencode --session ses_0150f8a11…` through the mux and died on arrival:

```
Unable to spawn opencode because: No viable candidates found in PATH …
```

`wezterm cli spawn -- <argv>` resolves the program against the **mux server's** inherited
environment. A `WezTerm` launched from the macOS Dock inherits launchd's default,
`/usr/bin:/bin:/usr/sbin:/sbin` — and neither Agent Program installs into any of those four
directories. Verified on the machine it happened on: `opencode` is `~/.opencode/bin/opencode`,
`claude` is `~/.local/bin/claude`.

The same command typed by hand into one of that user's own panes worked perfectly, because their
`default_prog` is `['/bin/zsh', '-l']` and that shell rebuilds `PATH` before anything runs.

So whether a Resurrect worked depended on **how `WezTerm` had been launched** — a Dock launch
failed, a launch from a terminal (which inherits the user's own environment) succeeded. A coin
flip, with no message that named the real cause, on the action CONTEXT.md calls the signature
move.

This is not a bug in a parser or a rule. It is agentlemancer having *no answer at all* to "where does
this program live?", and silently inheriting somebody else's.

### What the user's own panes do, measured

Two facts, measured on the incident machine on 2026-08-10 rather than assumed, because they
decide the spelling:

| invocation | resolves `claude`? | resolves `opencode`? |
|---|---|---|
| bare launchd `PATH` (what the mux server had) | no | no |
| `/bin/zsh -l -c …` | **yes** (`~/.zshenv`) | **no** |
| `/bin/zsh -l -i -c …` | yes | **yes** (`~/.zshrc`) |

A login shell alone would have shipped a fix that did not fix the reported incident: `opencode`'s
`PATH` line lives in `~/.zshrc`, which only an *interactive* shell reads. And `-l -i` is not an
escalation — it is precisely what `default_prog = ['/bin/zsh', '-l']` attached to a tty already
is. Running it is doing what the user's own panes do, which is the whole claim.

## Decision

### The wrapper

`agentlemancer_system::login_shell` is the one place a shell command line is composed in this
workspace, and `wezterm::spawn_argv` / `split_right_spawn_argv` are its only callers — both go
through one private helper, so no spawn in that module can be spelled without it (the structural
discipline `CliArgv` already applies to `--no-auto-start`, ADR-0009).

- **`/bin/zsh`, fixed and absolute.** Not `$SHELL`: agentlemancer's own environment is as launchd-bare
  as the mux server's when `WezTerm` was Dock-launched, so `$SHELL` is neither reliably set nor a
  claim about the *user's* shell when it is — and the environment that actually matters, the mux
  server's, cannot be read from agentlemancer at all. Not a `PATH` lookup, for the same reason the
  whole problem exists. `/bin/zsh` is macOS's system shell (the default since Catalina) and the
  shell the incident machine's `default_prog` names.
- **`-l -i`**, per the table above.
- **`exec`**, so the shell is replaced. This is load-bearing for attribution, not tidiness:
  `ps::recognize_agent_process` reads `argv[0]`, and `opencode::session_in_argv` reads the Session
  id out of the same command line. Without `exec` the process on that tty would be
  `/bin/zsh -l -i -c exec opencode --session …` — attributable to no Agent Program while still
  *naming* a Session, which is the shape that would hand a Card a shell's liveness. With `exec`,
  `ps` shows byte for byte what it showed before this ADR. Pinned twice: purely, in
  `login_shell`'s own tests, and live, in `agentlemancer-e2e`'s `j8`.
- **Every word single-quoted; a word that cannot be is refused** (`MuxError::ArgvUnquotable`,
  nothing spawned). The interpolated words are the program spelling and the Session id — both
  arrive from disk, both from programs agentlemancer does not control. `'\''`-splicing would have
  worked; refusing is the rule this project already applies to argv (Parse, Don't Validate), and a
  refusal naming the offending word beats a quoting trick nobody re-derives at review time. The
  pane's `cwd` is *not* interpolated: it stays an `OsString` argument to `wezterm` itself.

The wrapper applies to agent-program spawns **only**. agentlemancer's own `wezterm cli` invocations run
with no shell anywhere near them, and must keep doing so: they invoke a binary agentlemancer itself
resolved.

### The `[programs]` override

```toml
[programs]
claude   = "/Users/you/.local/bin/claude"
opencode = "/Users/you/.opencode/bin/opencode"
```

Both keys optional; unset means "resolve the bare name through the login shell", which is the
shipped default. A value must be an **absolute path with no single quote in it**, refused at
startup naming the file, the line, and what is accepted (Fail at Install Time — the alternative
is a relative path resolving against whatever folder a pane happens to start in, discovered
minutes later on a Resurrect). Existence is deliberately *not* checked: a path that exists at
startup may not at Resurrect time, and refusing to start over a program the user has not installed
yet would be refusing on a fact that is not yet true.

An unknown key inside `[programs]` — a third Agent Program named by a newer agentlemancer — is reported
and not fatal, exactly like every other unknown key.

There is deliberately **no `shell` key.** The shell is fixed on purpose; a configurable one is a
second answer to the question this ADR exists to give one answer to. If a machine without
`/bin/zsh` ever needs it, `[programs] shell` is the shape it would take — not built until someone
has one.

### Honest failure, and diagnosing it

Nothing new was added for the "it died instantly" case, because the machinery already answers it
truthfully and was verified to (`reconcile`'s
`a_spawn_whose_process_died_instantly_reads_starting_and_then_honestly_dead`): the Card reads
`Unknown · starting` while the spawn receipt stands (ADR-0007), then plain `Dead` with
`NoLiveProcess` once it lapses. Never Idle, never a receipt that outlives its window. The pane
itself shows `wezterm`'s own error, which is a pane agentlemancer created and is free to show it.

What `doctor` gained is the *question the incident could not answer*: three rows naming what every
spawn will exec — each program's resolved spelling, and the login shell with its flags and whether
it is present.

## Consequences

- **agentlemancer now requires `/bin/zsh`.** A machine without it cannot spawn at all; `doctor` says so
  in one line, and the e2e harness skips loudly (or fails under `AGENTLEMANCER_E2E_REQUIRE`) rather
  than pretending it exercised a spawn. The Linux reference image installs `zsh` for that reason.
  This is a real narrowing, taken deliberately over a fallback chain: a fallback is a coin flip
  with more steps, and this ADR exists to remove one.
- **The user's `~/.zshrc` now runs on every Summon and Resurrect.** Three consequences are
  recorded rather than solved (`login_shell`'s module docs are the authoritative list): an rc that
  ends in a takeover (`exec tmux`) takes over this spawn too and the agent never starts; an
  interactive startup writes its own output into the pane before the agent replaces the shell; and
  it costs whatever that startup costs, which the 45-second receipt window absorbs. All three are
  what the user's own panes already do, which is why they are accepted — declining to run their rc
  would mean *not* doing the thing this ADR promises.
- **`agentlemancer_system`'s "no shell is ever involved" rule now has exactly one exception**, named in
  the crate docs beside the rule rather than quietly outgrowing it.
- **A Session id holding a single quote is now un-resurrectable**, refused with a message naming
  it. No Agent Program observed mints such an id; if one ever does, the fix is `'\''`-splicing in
  one function, and the refusal is what makes that a decision rather than a silent behaviour
  change.

## Lenses

- **Do no harm to the observed** (prime directive): running the user's login shell is exactly
  what their own panes already do — the wrapper adds no new *kind* of thing to their machine, and
  reaches into no Agent Program's files or processes, so PRINCIPLES.md's enumerated reaches stay
  at four.
- **Never lie about state**: `exec` keeps the process table saying what it said before, so no Card
  gains a shell's liveness; and a spawn that dies still degrades `Unknown · starting` → `Dead`.
- **Determinism over inheritance** (the reasoning this ADR applies where no lens quite fits): the
  spawn's program resolution must be a decision agentlemancer made, not a property of how somebody
  launched a GUI. A fixed absolute shell is what makes the answer the same on every launch.
- **Fail at Install Time**: `[programs]` is validated at startup, so a typo is a refusal with a
  line number rather than a failed Resurrect next week.
- **Parse, Don't Validate**: `LoginShellCommand` has one constructor and a private field; an argv
  that cannot be composed safely is refused, never repaired.

## Amendment 2026-11-12 — shared escaping (Arc 22 slice 2, ruling G14)

The refusal of a single quote ends, for **every** spawn. `login_shell::quote` writes each `'` inside a
single-quoted word as `'\''` — close the quote, an escaped quote, reopen — the "one function" this record's
Consequences named. Every other byte stays literal inside the quotes, as before; a word holding NUL is still
refused (`exec` cannot carry it). One `quote` serves all three composers:

- `compose` — every Harness spawn: Summon, Resurrect, every placement, the Portal rotation and its fallback,
  `gent summon`, a Spell's `summon` and its prompt word; a word without `'` composes to the bytes it composed to
  before, so every such spawn is unchanged.
- `compose_with_boundary` — a Spell's captured run (an executable Spell's path, a `run` Step's command); the
  boundary nonce stays owned by the run supervisor, emitted on both streams before `exec`.
- `compose_pane` (new) — a `pane` Step: `/bin/zsh -l -i -c "{ '/bin/zsh' '-c' '<command>' } always { exec
  '/bin/zsh' '-l' '-i' }"` (slice 2b, OP-13: ADR-0057's slice 2b amendment — the `always` block keeps the login
  shell after a Ctrl-C), or `"exec '/bin/zsh' '-c' '<command>'"` with `then = "close"`. The same fixed shell and
  `-l -i` startup; the Hosted command isolated in its own `zsh -c`; no nonce (nothing reads a pane's output).

`[programs]` accepts an absolute path holding `'`; an empty, relative or NUL-holding path is still refused at
startup, naming the file, the line and "an absolute path to the harness, with no NUL character in it". A Session
id or a Spell path holding `'` is no longer refused. The fixed `/bin/zsh`, the `exec`, and agentlemancer's own
unwrapped `wezterm cli` calls are unchanged.
