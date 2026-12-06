# ADR-0023: Spells, the Spell runs

**Status**: Accepted; amended 2026-09-08, 2026-10-23, 2026-11-11, 2026-11-12 and 2026-11-13
**Date**: 2026-09-04

> 2026-12-03, moved from CONTEXT.md: **Cast** keeps its word when what is cast is a Spell; the object widens, not the
> verb. A refusal therefore names *what* was cast: one that names only the verb leaves a user who cast a Spell reading
> a sentence written about a Session. **Summon** is the Spellbook's first row so the overlay is never empty on a
> machine with no Spell, and so the built-in verb and the user's own verbs are read in one place. This record's body is
> left as written.

## Decision

A Spell is a flat, regular executable file in `config_dir()/spells/`. Its raw `PathBuf` is its
identity and execution value; its centrally scrubbed filename is presentation only. Summon remains
a vouched-for typed action and is always the first, visually distinct Spellbook row. User Spells
follow in raw Unix filename-byte order. Missing folders are empty without error; unreadable folders,
uninspectable entries, non-files, non-executables, non-UTF-8 paths, changed entries, unquotable paths,
and entropy failures remain distinct typed facts. Symlinks are followed by metadata and no directory
is recursed. Castability is revalidated immediately before spawn.

`S` opens the keyboard-only Spellbook over the whole sidebar. Successful OS spawn enters transcript
mode; a no-child refusal stays on the list. Transcript mode opens pinned newest, `j`/`k` and arrow
keys scroll one line and clamp, and `esc` returns to the list before another `esc` closes it. On the
bare sidebar, `esc` cancels a running Spell. `q` refuses and names both the running Spell and `esc`;
`ctrl+c` remains universal shutdown. The mouse has no Spellbook action.

The retained transcript is paired with the centrally scrubbed Spell name at the successful-spawn
commit point. That identity survives completion and no-child refusals with the transcript, and is
threaded explicitly through every Spellbook spawn and refresh projection. Transcript mode titles
itself with that name both while running and when the most recent completed run is reopened; it
never attempts to recover identity from transcript bytes or a fresh directory listing.

Running and completed status is a lower-priority clause in the existing remedy-first
`FooterMessage` composition, not a separately drawn footer. The ordinary flash/notice/hint and its
notice badge are composed with that status before the shared wrapping, height budget, and draw.
Consequently a running Spell remains visible without replacing a `q` remedy, action result, or
degradation message; typed Spell refusals enter the same transient flash precedence through a
shell-facing `UiState` transition.

One Spell runs at a time on a background thread. It is started through `/bin/zsh -l -i -c`, in the
spells directory, with a fresh process group and no stdin. Cancellation initiates a SIGKILL of the
group with a direct-child fallback and returns immediately so a continuing sidebar never waits for
cleanup. Shutdown is a distinct lifetime seam: it consumes the running handle and does not return
to the shell's quit path until the supervisor has signalled the group, reaped the direct child, and
settled the bounded drain. The process therefore cannot exit while shutdown remains merely queued
on a detached thread. Natural leader exit preserves its actual status, then kills remaining group
members. Every path reaps the direct child and continuously drains both pipes. Descendants
deliberately leaving the group are outside agentlemancer's authority. Post-terminal drain is bounded to
2000 ms; expiry publishes visible incompleteness and abandoned readers are generation-isolated from
later runs.

The production launch composition owns reservation through the OS spawn result. Every no-child
result after reservation — entropy failure, an unquotable path, or OS spawn failure — releases the
one-at-a-time slot while preserving the previous completed transcript. Only an actual child commits
replacement history. The lower process adapter remains separately callable for deterministic
process-mechanics tests; the sidebar reaches it through this launch composition.

The shell command emits a fresh 128-bit `/dev/urandom` nonce boundary on each stream immediately
before `exec`. Each stream attributes bytes before its own boundary as login-shell diagnostics and
bytes after it as Spell output; the boundary is consumed. Startup is `Started` only when both
boundaries arrived by terminal completion. Outcome is a product, not a winner: terminal cause,
startup classification, and output completeness are retained independently.

The context is frozen when the Spellbook opens. Before each spawn all seven context names are
removed: `AGENTLEMANCER_SESSION_ID`, `AGENTLEMANCER_HARNESS`, `AGENTLEMANCER_FOLDER`, `AGENTLEMANCER_CRYPT`,
`AGENTLEMANCER_CHAMBER`, `AGENTLEMANCER_REPO_ROOT`, and reserved `AGENTLEMANCER_PANE`. The first six are inserted
only when known, with Harness wire spelling and absolute paths. `AGENTLEMANCER_CONFIG_DIR` and
`AGENTLEMANCER_DATA_DIR` remain inherited. The environment is add-only and unversioned.

Output is never a command in this arc. Each stream is decoded incrementally, invalid UTF-8 becomes
replacement text, and controls and bidi-format characters are removed through the same central
security rule as titles without collapsing line structure. Lines retain stream and attribution.
Post-scrub retained lines cap at 4 KiB and a run caps at 64 KiB, both on character boundaries and
both visibly. Transcript overflow drops complete head lines and retains the newest. A transcript is
replaced only after a subsequent OS spawn succeeds, not by a no-child refusal or by its own exit.
Operating-system diagnostic prose enters renderable facts only through `DiagnosticDetail`, and a
spells-directory path only through `SpellFolder`; both constructors apply the central
`scrub_title_text` rule once. Raw `PathBuf` values stay on the filesystem/process side of that
boundary, while renderers can obtain only the folder's owned scrubbed presentation.
Spellbook-read failures, spawn failures, post-spawn process failures, and hostile config-directory
paths therefore cannot carry unsanitised text to the Spellbook, footer, outcome prose, or doctor.

Reader threads decode into a run-owned queue capped at 64 KiB of complete retained representation
before the sidebar polls it; they drop complete head lines and carry the exact drop count rather
than building an unbounded raw-chunk channel. Each stream's decoder additionally retains at most
one 4 KiB post-scrub partial line, so a child that never writes a newline is bounded before EOF as
well. A decoder stores that line in a fixed `[u8; 4096]` plus the fixed three-byte UTF-8 remainder
needed across reads; it has no raw backing line that can grow behind a capped projection. The
queue's two decoders are the core-owned `StreamDecoder` policy. Their observation seam borrows the
occupied slices of those exact stores rather than returning self-reported counts or copies; the
system transport exposes the same borrow inside a lock-scoped callback. The system reader therefore
cannot reimplement UTF-8, scrubbing, or line-cap policy to account for its bound.
`SpellOutputTransport` is the exact transport held by `RunningSpell`, and its injectable chunk
producer exists to make arbitrary OS read boundaries deterministic in acceptance tests, not as a
second spawn path. Both this queue and the transcript charge one framing byte per retained complete line in
addition to UTF-8 text, so an infinite stream of empty lines is bounded. One poll can therefore
inspect at most that fixed amount of work. `RunningSpell::buffered_output` observes total and
partial retained bytes, retained complete lines, and dropped complete lines without draining it;
this is the contract seam distinguishing reader-side bounding from poll-time truncation. The queue
belongs to `RunningSpell`, so a reader abandoned after drain grace has no reference to a later
run's queue or transcript.

Doctor prints the folder, raw identity-preserving escaped filenames, and typed findings. Printable
ASCII is literal; every other Unix filename byte is lowercase `\xNN`; backslash is `\x5c`.

## Worked Spell

This uses only the frozen environment and ordinary tools. Its named ignored files are explicit,
and every path is absolute because the working directory is the spells directory.

```sh
#!/bin/sh
set -eu
: "${AGENTLEMANCER_FOLDER:?select a Session with a folder}"
: "${AGENTLEMANCER_REPO_ROOT:?select a Session in a repository}"

parent=$(dirname "$AGENTLEMANCER_REPO_ROOT")
name="$(basename "$AGENTLEMANCER_REPO_ROOT")-spell-worktree"
target="$parent/$name"
git -C "$AGENTLEMANCER_REPO_ROOT" worktree add -b agentlemancer-spell-worktree "$target"
for relative in .env .opencode/local.json; do
  source="$AGENTLEMANCER_FOLDER/$relative"
  if [ -f "$source" ]; then
    mkdir -p "$target/$(dirname "$relative")"
    cp "$source" "$target/$relative"
  fi
done
pane=$(wezterm cli spawn --cwd "$target" --)
wezterm cli split-pane --pane-id "$pane" --right --cwd "$target" --
```

## Honest negatives

agentlemancer does not sandbox user executables. A same-user Spell retains ordinary OS authority: it can
modify files, signal agentlemancer, or open its inherited controlling terminal directly. agentlemancer only
promises that captured stdout/stderr is never interpreted as a command in Arc 5a and is scrubbed
before agentlemancer renders it. A shebang-less executable may be interpreted by `/bin/sh` through the
platform's `execvp` fallback; agentlemancer reports actual diagnostics and status rather than fabricating
`ENOEXEC`. `NotARepository` and `Unknown` both omit `AGENTLEMANCER_REPO_ROOT`; a Spell needing the
distinction must probe git. `AGENTLEMANCER_PANE`, queries, the `@gent` protocol and its verbs, metadata,
glyphs, mouse support, animation, CLI casting, embedded VMs, and process descendants that call
`setsid` are absent.

## CONTEXT.md and docs/PRINCIPLES.md additions (applied by the operator at merge, atomically)

No further CONTEXT.md vocabulary is required; `Spell`, `Spellbook`, and widened `Cast` already
exist. Add this dated paragraph to PRINCIPLES.md:

> **2026-08-27, scoped Spell exception to Fail at Cast Time.** agentlemancer cannot preview or vouch for
> arbitrary user-owned executable code. A Spell runs only on an explicit Cast, with the user's
> ordinary OS authority. agentlemancer instead vouches for its own channel: captured bytes are never
> commands in Arc 5a and are scrubbed before rendering. This is not a sandbox.

## Addendum 2026-09-08 — on Linux the group kill never reached the group

Measured in the project's own e2e image (Debian bookworm, procps `kill`) under `strace`, while
chasing the first Linux run of J16: `kill -KILL -2090` — the spelling `kill_process_group` and
`agentlemancer_system::kill_group` used for "signal the Spell's whole process group" — executes as
`kill(-2, SIGKILL)`. procps reads a bare `-<pid>` as an *option* and stops at its first digit; the
Spell's group was never signalled on Linux, and process group 2 was. On a desktop that is nobody;
inside a fresh container it is the test runner itself, which is how the whole J16 process tree
died by SIGKILL before it could print a line. macOS's BSD `kill` accepted the bare form, which is
why every measurement this ADR rests on was green there. Both parsers honour `--`, and both call
sites now spell `kill -KILL -- -<pid>`. The contract test `a8_and_a32_cancel_shutdown_and_natural_exit_all_kill_the_process_group`
is what pins it on Linux — it ran there for the first time the same day, once CI installed the
`/bin/zsh` the Spell runs need.

## Revision 2026-10-23 — the Spell's input (ADR-0045)

Two of this record's negatives end with Arc 19 (L12, L18). **Metadata**: a Spell may carry one
header line, `# agentlemancer: input "<label>"`, within its first 16 lines and 4096 bytes; agentlemancer reads
it without executing the Spell and prompts with the label before casting. **The environment**:
`AGENTLEMANCER_INPUT` joins the closed set of names always removed from what agentlemancer inherits (eight
now), and is set only to the line typed in the Spellbook's field. Everything else here stands:
one at a time, no stdin, no sandbox, no `@gent` protocol, no CLI casting. ADR-0045 holds the format.

## Note 2026-11-11 — Arc 22 slice 1 (proposed with ADR-0057)

A Spell is an executable file **or** a Spell file: a non-executable `<name>.toml` in the same flat
folder, holding inputs and ordered steps (ADR-0057). Executable treatment wins whatever the name. The
one-at-a-time slot, the transcript caps, null stdin, the process group and the boundary nonce are
shared by both, through one coordinator; a Spell file reserves the slot from its `enter` through its
check and answers, and replaces the previous transcript only at its first attempted effect, where an
executable still commits only on a child. The negative "metadata" is revised by ADR-0057; the `@gent`
protocol is dropped for good, a step's values travelling through `$AGENTLEMANCER_OUTPUT` instead.
Output stays inert and is never a command or a value. Mouse support stays out (slice 4 revises it).

## Note 2026-11-12 — Arc 22 slice 2 (with ADR-0057's amendment)

A Spell file's `pane` Step is the one process a Spell starts that it does not capture: it runs in a WezTerm pane,
in the user's login shell, and is never waited for, read or reaped — its output reaches no transcript and is never
a command or a value. The captured boundary (one at a time, null stdin, process group, nonce, caps) stays the
`run` Step's and the executable Spell's. An executable Spell whose path holds `'` now casts (ADR-0010's amendment).

## Note 2026-11-12 — Arc 22 slice 3 (with ADR-0058)

A Spell file may claim a digit (`key = 1..9`); an unmodified digit on the main screen or in the Spellbook's list casts
it, through the same one-at-a-time slot, check and account as `enter` in the Spellbook. A digit during a run is
refused with this ADR's `already running` words, naming the running Spell. Executable Spells are cast from `S` only:
they have no key and no glyph.

## Amendment 2026-11-13 — Arc 22 slice 4: the mouse casts through the Spell bar, armed first (G20)

The sentences "keyboard-only Spellbook" and "The mouse has no Spellbook action" stay true of the **Spellbook**: no click
casts from the book, its list, its input field or its picker. In the immersive presentation, from 80 columns, the footer's
**Spell bar** (ADR-0058's amendment) takes clicks: a first left click arms a Bar slot, a second left click on the armed slot
casts it exactly as its digit does — the same one-at-a-time slot, check, refusals and account (a click during a run gets the
digit's `already running` refusal). Casting without arming stays out. Executable Spells have no key and are never on the bar.
