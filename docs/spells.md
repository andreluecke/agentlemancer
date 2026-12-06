# Spells

A Spell is something you cast from agentlemancer to set work up: a script you wrote, or a Spell file
that creates a worktree, starts agents and opens panes in a declared layout. Spells live in the
`spells/` folder of agentlemancer's config directory (`~/.config/agentlemancer/spells/` by default; see
[Files and uninstall](../README.md#files-and-uninstall)). They are cast from the keyboard-only
**Spellbook** (`S`), by a digit key, or from the immersive footer's **Spell bar**.

Decisions: [ADR-0023](adr/0023-spells-the-spell-runs.md) (executable Spells),
[ADR-0045](adr/0045-sweep-and-the-spells-input.md) (the input header),
[ADR-0057](adr/0057-the-declarative-spell-file.md) (Spell files),
[ADR-0058](adr/0058-spell-keys-glyphs-and-the-dynamic-key-map.md) (keys and glyphs).

In the plain presentation a Spell is called a *script* and the Spellbook `Scripts`.

## Executable Spells

Any executable file in the spells folder is a Spell. It is your own code, run with your normal OS
authority; it is not sandboxed. What it prints to stdout and stderr is shown in the Spellbook's
transcript as text only: even a line shaped like a `@gentle` command is never interpreted.

### Asking for one line of input

A Spell whose file carries the header comment `# agentlemancer: input "<label>"` makes the Spellbook
ask for one line, labelled so, before casting. The header must start at column 0, within the file's
first 16 lines and first 4096 bytes; there is one per file, and the label is 1 to 64 characters with
no quotes. `enter` casts with the line in `$AGENTLEMANCER_INPUT` (1 to 1024 characters); `esc` casts
nothing.

A Spell without the header casts in one key and is never given `AGENTLEMANCER_INPUT`, even when
agentlemancer's own environment has one. A header that cannot be read (malformed, over-long, repeated,
cut off by the 4096-byte limit) is reported on the Spell's row and by `gentle doctor`, and the Spell is
not cast. The header is read from the file; the file is never run to learn it.

A ticket Spell built on `gentle worktree add` and `gentle summon`:

```sh
#!/bin/sh
# agentlemancer: input "Ticket or URL"
set -eu
ticket=$(printf '%s' "$AGENTLEMANCER_INPUT" | sed 's#.*/##')
cd "${AGENTLEMANCER_REPO_ROOT:?select an agent of the project first}"
worktree=$(gentle worktree add "$ticket")
gentle summon claude "$worktree"
```

## Spell files

A Spell can also be data: a non-executable `<name>.toml` in the same folder. It declares optional
`[[inputs]]`, asked first and in order (a text field, or a `choices` picker), and ordered `[[steps]]`
of four kinds:

| kind | what it does |
|---|---|
| `run` | runs a zsh command and waits for it |
| `worktree.add` | creates a worktree the way `n` does: an existing local branch is checked out, else the one remote-tracking branch, else a new branch from the base; nothing is fetched |
| `summon` | starts an agent |
| `pane` | opens a WezTerm pane running a literal command |

A cast shows a form under the list, then runs each step in turn. The first failure stops it, and the
Spellbook's transcript (`S`) says what ran, what failed, what was skipped and what was left behind.

`{input.<id>}` and `{steps.<id>.<result>}` fill a step's `name`, `cwd`, `harness`, `title` and
`prompt`. A `run` or `pane` command is never filled in: it reads the environment variables
`AGENTLEMANCER_INPUT_<ID>` and `AGENTLEMANCER_STEP_<ID>_<RESULT>` instead, and a `run` step writes its
results as `key=value` lines to `$AGENTLEMANCER_OUTPUT`. What a `run` prints goes to the transcript and
is never an instruction; what a `pane` prints stays in its pane.

### Layout

A `summon` or `pane` step opens its pane with `at`:

- `"tab"`: a new tab in agentlemancer's window;
- `"window"`: a new window;
- `"split"`: beside the pane of an earlier `summon` or `pane` step named by `anchor = "<id>"`, in the
  `direction` `"right"`, `"down"`, `"left"` or `"up"`, taking `percent` (an integer from 10 to 90;
  without it, half) of the anchor. A split never falls back to the focused pane.

A new tab or window is titled `ψ <short>` when its folder is a worktree, else with the Spell's name;
`title` replaces either. A split stays in its anchor's tab. A `summon` without `at` lands where Summon
lands.

**Final focus.** When every step has run, one pane comes to the front: the last step with
`focus = true`, else the last agent summoned, else the last pane opened. A Spell that did not finish
moves no focus, and reports which of its new panes are their tab's active pane.

### Panes and prompts

A `pane` step runs its `command` as `/bin/zsh -l -i -c "…"`: zsh's login and interactive startup first
(always `/bin/zsh`, whatever your own login shell is; see
[how agents are started](cli.md#how-agents-are-started)), then the command in a fresh `zsh -c` (an
`exit`, an error or a Ctrl-C in it ends only that child), and then the pane stays open as an
interactive zsh login shell. With `then = "close"`, the pane's shell ends with the
command; whether WezTerm then closes the pane is your own `exit_behavior`, which agentlemancer never
changes. A Ctrl-C while zsh is still starting ends the pane before its command runs. The
step is done once WezTerm has opened the pane; the command's exit status is never read.

A `summon` may carry a `prompt`, the agent's first message, passed as one argument on its command line
and never typed into the pane. For `claude`, a leading `/` runs that slash command or skill and an
`@path` attaches that file; `omp` takes `/` and `@` as plain text. `gentle spell check` refuses a prompt
a Harness cannot take as a message: for `claude`, one that is only the name of a `claude` subcommand
(`update`, `mcp`, …); for `opencode`, one that starts with `/`. A single quote is fine in any command,
path or prompt: every spawn escapes it.

### Examples

A worktree with an agent, its build beside it, and the agent focused (example (a) of the reference
file):

```toml
version = 1
name = "Branch with agent and build"

[[inputs]]
id = "branch"
label = "Branch name"

[[steps]]
kind = "worktree.add"
id = "wt"
name = "{input.branch}"

[[steps]]
kind = "summon"
id = "agent"
harness = "claude"
cwd = "{steps.wt.path}"
at = "tab"

[[steps]]
kind = "pane"
command = "make build"
cwd = "{steps.wt.path}"
at = "split"
anchor = "agent"
direction = "right"
```

Review a pull request (example (b)). Looking the pull request up and fetching its branch is your own
script, `~/bin/pr-branch`; agentlemancer never fetches and never calls `gh` for a Spell:

```toml
version = 1
name = "Review a pull request"

[[inputs]]
id = "pr"
label = "PR number"

[[steps]]
kind = "run"
id = "lookup"
command = "~/bin/pr-branch \"$AGENTLEMANCER_INPUT_PR\""
outputs = ["branch"]

[[steps]]
kind = "worktree.add"
id = "wt"
name = "{steps.lookup.branch}"

[[steps]]
kind = "summon"
id = "agent"
harness = "claude"
cwd = "{steps.wt.path}"
at = "tab"
prompt = "/pr-walkthrough {input.pr}"

[[steps]]
kind = "pane"
command = "hx ."
cwd = "{steps.wt.path}"
at = "split"
anchor = "agent"
direction = "right"
```

A worktree, then an agent chosen at cast time:

```toml
version = 1
name = "Worktree with agent"

[[inputs]]
id = "branch"
label = "Branch name"

[[inputs]]
id = "agent"
label = "Agent"
choices = ["claude", "opencode", "omp"]

[[steps]]
kind = "worktree.add"
id = "wt"
name = "{input.branch}"

[[steps]]
kind = "run"
command = "git status --short"
cwd = "{steps.wt.path}"

[[steps]]
kind = "summon"
harness = "{input.agent}"
cwd = "{steps.wt.path}"
```

### Writing and checking Spell files

- `gentle spell new <name>` writes `<name>.toml` in the spells folder: the complete, commented
  reference of the format (every field, kind and placeholder, a glyph palette, and examples (a) and
  (b) with `key = 1` and `key = 2`, ready to uncomment). It never overwrites a file.
- `gentle spell check [<file>]` checks one Spell, or the whole folder, without running anything. It
  prints only problems, one per line with the file and line, and exits 1 when there is one.
- `gentle doctor` shows a row per Spell file from the same checker.

## Keys and glyphs

A Spell file may claim a digit key, `key = 1` to `9`, and carry a glyph, `glyph = "🔥"`. The digit is
pressed alone, from the main screen or the Spellbook's list, never in a text field; `0` and a modified
digit cast nothing and say so. The file is read afresh at every press, so an edit takes effect at the
next one. A broken file is refused with its file and line, and a key that two files claim refuses
both; `gentle spell check`, `gentle doctor`, the Spellbook's rows and the key map (`?`, under NUMBER
KEYS) all say so.

The glyph is one character of one or two cells, drawn in a two-cell slot before the name: a one-cell
glyph is followed by a space, and `❄️` is drawn `❄`. A missing glyph is drawn `✧` without complaint. A
refused glyph (several emoji joined into one, a flag, a skin tone, whitespace) is drawn `✧` too, is
reported by `gentle spell check` (which then exits 1) and as a `gentle doctor` row (doctor itself still
exits 0), and never stops the Spell from being cast. The ASCII tier draws the key's digit (or `*`) in
the slot and uses seven-bit characters only.

## The Spellbook

`S` opens it. It lists Summon first, then the keyed Spells in digit order, then the rest by file name.
Its rows keep the same columns at every width (marker, digit, two-cell slot, name); a long annotation
is cut at the right edge (`…`, or `~` in ASCII):

| columns | immersive | plain |
|---|---|---|
| 40 | `  1 🔥 Build  [checked at cast]`, `  3 ⎈  Cluster  [takes 1 input, checked…` | `  1 🔥 Build  [checked when sent]` |
| 187 | `  1 🔥 Build  [checked at cast]`, `  3 ⎈  Cluster  [takes 1 input, checked at cast]` | `  1 🔥 Build  [checked when sent]` |

An executable Spell's row has no digit or glyph (`       deploy`). The Spellbook and `gentle doctor`
also say which Spells take input.

While a Spell runs, the footer carries its glyph and progress (`🔥 Spell 'Build' · step 2/3: run`). A
finished or failed Spell's outcome is drawn in full where it fits the pane and compact otherwise:

| columns | immersive | plain |
|---|---|---|
| 40 | `🔥 Spell 'Build' finished` | `🔥 script 'Build' finished` |
| 187 | `🔥 Spell 'Build' finished: all 3 steps ran` | `🔥 script 'Build' finished: all 3 steps ran` |

The full form starts at 42 columns for `Build` in immersive, at 43 in plain. A Spell of exactly one
step says `its one step ran` instead (`🔥 Spell 'Build' finished: its one step ran`).

## The Spell bar

The Spell bar is drawn only in the immersive presentation and only from 80 columns; plain draws none.
It holds one slot per key some Spell file claims, in digit order, in the footer's last rows:

- from 80 to 124 columns, the *compact bar* on the keycap line: each slot is the digit and its two-cell
  glyph, one cell apart;
- from 125 columns, the *hotbar*: two rows, ` 1 🔥` above and the name below, eight cells a slot (ten
  from 187 columns).

| columns | immersive footer, last row(s) |
|---|---|
| 79 | `j/k move  ? keys  q quit` (no bar) |
| 80 | `j/k move  ? keys  q quit                                    1🔥 2❄  3⎈  4✧  5🌿 ` |
| 125 | `1 🔥     2 ❄      3 ⎈      4 ✧      5 🌿    ` over `Build    Freeze   Cluster  Plain    Rebuil… ` |
| 187 | `1 🔥       2 ❄        3 ⎈        4 ✧        5 🌿      ` over `Build      Freeze     Cluster    Plain      Rebuild … ` |

Slots that do not fit are counted in `+N`; a click on it opens the Spellbook, and every slot is still
cast by its digit. A key two files claim, or a broken file, keeps its slot, drawn `3! ` (hotbar:
`twice`, `broken`), and is never rebound. The keycaps and the tip keep the left of the footer (the tip
moves above the keys while a bar is drawn). A frame too short to keep five list rows draws no bar, and
`S` and the digits still cast everything.

**Casting with the mouse.** The Spell bar is the one place a Spell is cast with the mouse. A first
click arms a slot (a `➤` in its first cell under `NO_COLOR`, `&` in ASCII) and the footer names its
steps and how to cast: `armed 🔥 Build · run · click again or press 1 to cast`. A second click on the
armed slot casts exactly as the digit does: the file is read afresh, with the same refusals and the
same input field. A third click arms again. `esc`, a right click, a click elsewhere or any other key
disarms the slot, and so do an overlay, a lost focus, a resize and a Spell starting to run. There is no
timer, and arming a slot never touches an armed Card or worktree. An accepted cast flashes its slot and
fades it back over 1.5 seconds (a bold-only flash under `NO_COLOR`, none with `[list] animation =
"off"`); a refusal gets the ordinary message and no fade.
