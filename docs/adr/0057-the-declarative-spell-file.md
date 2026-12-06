# ADR-0057: The Spell file — a declarative Spell's format, its check, the step environment and the result file

**Status**: Accepted; amended 2026-11-12, 2026-11-13 and 2026-11-15. The decision below covers the format's first part;
the amendments of 2026-11-12 complete it (pane steps, layout, prompts, the lifted apostrophe barrier) and add the
key and glyph rules.
**Date**: 2026-11-11 (Arc 22, slice 1)
**Amends**:
- ADR-0023: a Spell is an executable file **or** a Spell file (below). The negatives "metadata" and "the
  `@gent` protocol and its verbs" are revised as the arc rules: a Spell file has metadata and steps; the
  protocol is dropped for good, its purpose served by `$AGENTLEMANCER_OUTPUT`. Output stays inert.
- ADR-0045: its header is untouched and applies to executable Spells only; a Spell file declares its
  inputs in TOML.
- ADR-0044: the cockpit's creation outlives its caller; a Spell's `worktree.add` step is the one
  stoppable creation.
- ADR-0024: the Spell's off-input-path threads — check, Step, the `run` Step's start (entropy, result
  directory and file, `Command::spawn`) and the survival observation — the result-file read on the run
  supervisor, and one exclusion accessor.

**Authority**: the arc's one-way doors already ruled; rulings G1–G8, G18, G19, G22; the operator's
answers Q3–Q21, Q29–Q35, Q49 and `words_delegation`.

## Context

A Spell today is an executable the user wrote (ADR-0023); its one input is a header comment
(ADR-0045). The operator's procedures — ask for a name, make a worktree, start an agent, run a build —
are mostly agentlemancer's own verbs in order, with a script now and then (G1). They are written by an
agent as often as by hand (G22), so the format must be strict, checked before anything runs, and say
exactly where it is wrong.

## Decision

**The file.** A Spell file is a non-executable regular file named `<name>.toml` (exact lowercase
suffix) directly in `config_dir()/spells/`. Discovery stays flat and executable-first: an executable
file is an executable Spell whatever its name; symlinks, raw-path identity, FIFO refusal and
unreadable-entry rows are unchanged; a real directory named `x.toml` is not listed (as today), and a
symlink to a directory, a FIFO or a socket named `x.toml` is today's not-regular-file row. UTF-8 TOML, at
most 65 536 bytes.

**The envelope**: `version = 1` (required), `name` (required, 1–64 characters), optional `key` and
`glyph` (kept; validated by slice 3), `[[inputs]]` (0–8) and `[[steps]]` (1–16). An unknown field,
table, kind or version is a finding at its source line; a duplicate key is TOML's own error at its line.

**Inputs**: `id`, `label` (1–64), optional `choices` (1–16 distinct values of 1–256 characters). Asked in
file order; a text Answer is 1–1024 characters exactly as typed, never empty; a picker starts on its
first value and needs `enter`; no default.

**Steps**: `kind` is `worktree.add`, `summon`, `pane` or `run`; `id` is optional and needed only for a
Step whose Results are used. Fields: `worktree.add` — `name` ★, `repo`; `run` — `command`, `cwd` ★,
`outputs`; `summon` — `harness` ★, `cwd` ★ (and slice 2's `at`, `direction`, `percent`, `anchor`,
`title` ★, `focus`, `prompt` ★); `pane` — slice 2's. Slice 1 runs `run`, `worktree.add` and a `summon`
with only `harness` and `cwd`; a `pane` step or a slice 2 summon field is a finding that makes the Spell
not castable — never reported runnable.

**IDs**: `^[a-z][a-z0-9_]{0,31}$` for Input and Step ids and Result keys.

**References** (★ fields only): `{input.<id>}`, `{steps.<id>.<result>}` of an earlier Step, `{{` and
`}}` for literal braces; non-recursive; 16 per field, 64 per file; a field is at most 4096 bytes before
and after filling. A `command` is literal zsh source, never filled in.

**Results**: `worktree.add` → `path`, `branch`, `short`; `summon` → `pane` (not text); `run` → the keys in
its `outputs` it wrote. Published only when the Step ran; an unknown Result is absent, never empty.

**Environment of a `run` command**: the cockpit's environment snapshotted at cast initiation; the legacy
eight `AGENTLEMANCER_*` names, every `AGENTLEMANCER_INPUT_*` and `AGENTLEMANCER_STEP_*` name and
`AGENTLEMANCER_OUTPUT` removed; then the frozen Card's legacy context (as ADR-0023 sets it),
`AGENTLEMANCER_INPUT_<ID>` per Answer, `AGENTLEMANCER_STEP_<ID>_<RESULT>` per published Result (unset
when absent, empty when empty), `AGENTLEMANCER_OUTPUT`, `PWD`. Names that would collide are a finding.
stdin is null. The login shell's startup files run first and may change a variable; agentlemancer
promises the environment it hands the shell, not what the user's startup files make of it.

**The run**: `/bin/zsh -l -c "printf <boundary>; printf <boundary> >&2; exec '/bin/zsh' '-c'
'<command>'"`, composed only by `login_shell::compose_with_boundary` (ADR-0010; its apostrophe refusal
is a check finding until slice 2 lifts it), in the Step's `cwd` (default: the spells folder), with the
existing supervisor, caps, nonce and process group. No deadline; `esc` stops it.

**`$AGENTLEMANCER_OUTPUT`**: a fresh `output` file (0600) in a private `agentlemancer-step-<32 hex>`
folder (0700) under the system temp folder. Read only after an exit 0 with both boundaries, by its
recorded identity (`O_NOFOLLOW`, same device and inode, same owner, a regular file of at most 65 536
bytes); the folder is removed after every run Step. Grammar: UTF-8; lines end at LF, a CR before the
LF is dropped, the last line may lack its LF; an empty line is skipped; any other line is `key=value`
split at the first `=`; the key is a declared output id with no surrounding whitespace removed; the
value is every following byte (spaces, tabs, `=` kept; may be empty; no CR, no NUL; at most 4096 bytes);
a key at most once. Anything else fails the Step and publishes nothing. Stdout is never read for a
Result and is never a command.

**Paths**: absolute kept, relative joined to the spells folder, `~` never expanded (a finding).

**The check.** One checker for a cast, `gent spell check` and `gent doctor`: TOML and the envelope,
fields and their types, ids, references (existence, earlier Step, Result type), fixed values, environment
collisions, the composer's refusal of a `command`, each `repo` (must be a repository with a main checkout) —
before any input is asked. **One value rule** covers fixed values, the answered gate and the produced
values: every refusal the consumer makes from a value alone — a Harness, a `~` or empty or NUL path, the
length bound, a branch name `git check-ref-format --branch` refuses, and a name that leaves no folder name once
slugged — is decided by the same functions at every gate, with one wording. A value is judged where it is
known: a literal, and a field built from choices in any embedding (`{input.h}p`, `{input.a}-{input.b}`), is
judged for every combination (at most 64 per field; at most 16 distinct names asked of git at the fixed gate;
what a bound leaves out is judged at the answered gate, still before Step 1), a branch name in the file's own
folder when no repository is named (the verdict does not depend on the root); what only the world decides —
refs, remotes, the path template, an occupied target — is decided by the Step's own planning, a refusal before
any effect. A cast also needs, before any input, a frozen project that is a repository when a `worktree.add` has no
`repo`. After the last Answer, every value made of Answers and literals is checked by the same rule before
Step 1 — so an Answer no Step could consume is refused before an earlier Step's effect, never after it — and the Spell file is read once more and compared
byte for byte with what was checked: an edit made while the Inputs were being answered refuses the cast
before any effect, never applying old Answers to a new file. A value made from a Result is checked
immediately before the Step that uses it, and its refusal is the complete located Finding and names what
earlier Steps made. Every finding: file, line, reason, remedy, in both presentations.

**The engine.** One shell coordinator for executable Spells and Spell files, generation-tagged, one
background operation at a time, **owned until it has settled**: `esc` during a check cancels the cast at
once but the slot stays held until that read-only thread has answered (a cast meanwhile is told so), and its
late answer is dropped. The input path reserves, freezes the context and starts a thread; the revalidation,
read, parse, checks and git reads are off it, and so is a `run` Step's start (the entropy, the private
result directory and file and `Command::spawn`): a worker starts it and hands the supervisor-owned child
over by wake, and an `esc` during the start cancels the child on arrival. The one-Spell slot is reserved from `enter` through checking
and answering; the previous transcript, footer outcome and history are kept until the **first attempted effect**
(a `run` child exists; the creator is about to be called; the WezTerm spawn is about to be issued) — a Spell whose
first Step is refused or stopped before that, in its own planning (an occupied target, a name on two remotes), is
told once (`did not start: step 1/N … was refused`) and changes no history, while a later Step's refusal is an
ordinary failed Step. Steps run in order and stop
at the first that does not run; nothing is rolled back; the transcript and the footer say which ran,
failed, were stopped, ended unknown or were skipped, and what was left behind — **observed once at
settlement** (held, gone or unknown), never remembered. `worktree.add` is the `n` key's creation (L15, no
fetch, no force, the user's hooks, the read-back) through the creator's stoppable method: `esc` kills git's
process group, the read-back says what is there, and the creation exclusions (ADR-0043, ADR-0045, ADR-0056
gates, `n`) hold until that is observed. Before a Step's outcome is recorded the UI thread does what
`Shell::act` and the `n` key do for their writes: the repo cache is invalidated and the gather generation
advances for every attempted creation or pane spawn, so no pre-write gather can overwrite the result.
`summon` lands as `gent summon` does with no preferred pane — never a picker.

**`gent spell new <name>`** writes `<name>.toml` (name `^[A-Za-z0-9][A-Za-z0-9_-]{0,63}$`), exclusive
create, never overwriting: a passive, fully commented reference (slice 1's part), printing its path.
**`gent spell check [<file>]`**: findings only on stdout; exit 0 clean, 1 on a finding, 2 on usage; no
flags.

## Rejected alternatives

- **YAML, or kind-named tables** (`[[worktree]]`, `[[run]]`): Q1, Q5 — one discriminated list keeps the
  order the steps run in.
- **Interpolating values into commands**: G4 — a value is data; a command never changes with it.
- **Stdout lines as Results**: P2 and ADR-0023 — output is never a command or a value.
- **Reading and checking every Spell file when `S` opens**: file and git I/O on the input path;
  listing stays a metadata read (moving even that off the input path is slice 3's catalog refresh).
- **Trimming answers, defaults, or a picker that accepts on open**: Q6.
- **A placeholder in `repo`**: it would defeat G7's check-time refusal.

## Consequences

- One-way doors: the file name rule, every key and kind spelling, the id grammar, the reference
  grammar, the Result names, the environment names, the result file grammar and bounds, the two CLI
  verbs' grammar and exit codes. Add-only from here, by review.
- No config key, data-dir file, persisted shape or hook change; no dependency (the binary crate already
  parses TOML); no fetch, `gh` call or force.
- Executable Spells, their header, environment, cancellation and transcript are byte-for-byte as before.

## Amendment 2026-11-12 — Arc 22 slice 2: panes, layout, prompts, escaping, the complete reference

**Status**: Accepted. Completes the format; the key and
glyph rules are the third amendment's.

**Every kind runs.** A `pane` Step and every `summon` field run; the findings "pane steps cannot run in this
version" and "`<field>` on a summon step cannot run in this version" are retired.

**Layout.** `summon` and `pane` take `at = "tab" | "window" | "split"` (required on a `pane`; on a `summon`,
absent keeps Summon's landing). A split names `anchor` — the id of an earlier `summon` or `pane` Step — and
`direction = "right" | "down" | "left" | "up"`, and may give `percent`, an integer from 10 to 90 (absent: half).
`anchor`, `direction` and `percent` exist only on a split; there is no focused-pane fallback and no cells field.
`title` (★, 1–64 characters, no control character) exists only with a new tab or window. A new tab or window is
titled `ψ <short>` when its folder is a worktree, else with the Spell's name; `title` replaces either; a split
keeps its anchor's tab title. The `Mux` port grows one typed request, `spawn_layout(LayoutSpawn)`, and
`activate_spawned`; Card placement, Call, Banish and the Portal rotation are untouched.

**`pane`.** `command` (literal zsh source, as `run`'s), `cwd` ★ (default the spells folder), `then = "close"`
(optional). The pane runs `/bin/zsh -l -i -c "{ '/bin/zsh' '-c' '<command>' } always { exec '/bin/zsh' '-l' '-i' }"`
(slice 2b's form, OP-13, below) — the fixed login startup, the command isolated in its own `zsh -c`, then, however
that child ended, a Ctrl-C included, the pane's shell replaced by an interactive login shell that stays — or, with
`then = "close"`, `… -c "exec '/bin/zsh' '-c' '<command>'"`. WezTerm's
`exit_behavior` is never changed. The Step ends at the **Handoff**: WezTerm names the new pane (and its title, when
one was asked for, is set). agentlemancer never waits for, reads or reaps the command; its exit status is never
the Spell's. The pane's environment is the cast's snapshot with this ADR's edit (the inputs, the earlier Results,
the frozen context, `PWD`; no `AGENTLEMANCER_OUTPUT`), installed as the environment of the one `wezterm cli`
process that opens it — measured: WezTerm gives a new pane its client's environment — never by mutating the mux
and never in argv. A `summon`'s agent gets the cockpit's environment, as every Summon.

**Results.** `pane` → `pane`, as `summon`; no tab or window Result.

**Prompts.** `prompt` (★, 1–4096 bytes, no NUL) on a `summon` is one argument of the Harness's own command
line, built by its adapter (`summon_argv(Some(prompt))`) in the forms the operator's desk capture C1 (2026-11-12)
measured as literal first messages: Claude Code `claude -- <prompt>`, opencode `opencode --prompt=<prompt>` (one
argv word), omp `omp -- <prompt>`; the help-only forms (`claude <prompt>`, `opencode --prompt <prompt>`,
`omp <prompt>`) failed C1 and are not used. Never typed into the pane, never a print or headless mode. A prompt
with a leading dash, flag-shaped prose, a newline, `'`, `$`, `;` or backticks reaches each Harness as its literal
first message.

Two cases C1 measured are refused at the check, at the fixed gate for a literal prompt, the answered gate for an
Input-fed one and the consumer for a produced one, before any effect (F64): a Claude Code `prompt` that **is**
one of Claude Code's command names (`update` starts a self-update even after `--`; `update please` and `mcp list`
are literal) and an opencode `prompt` that starts with `/` (the TUI leaves it in its input box and never submits
it). The agents crate decides both (`prompt_refusal`); core holds only the function and the two reasons.

Two are passed through and documented: a Claude Code prompt's leading `/` runs that slash command or skill (C2
passed: a user skill dispatches), and an `@path` in it attaches that file's content to the turn; omp takes `/` and
`@` as plain text. The reference's `prompt` comment says so.

**Final focus.** When every Step has run, the last Step with `focus = true` (`focus = false` is a finding), else
the last `summon`, else the last `pane`, is brought to the front of its window (`activate-tab`, `activate-pane`)
and read back from a fresh listing; a pane in another window is raised only by the WezTerm bridge, said "asked"
until its record says "raised". No Step activates or raises anything before then — a `summon` without `at` lands
through the same planning, titling and outcome rules as Summon but without Summon's activation, which makes S1's
Step-time raise move here. A Spell that did not finish applies no focus; its settlement reads the
one listing it already makes and says, for each pane it opened, whether it is its tab's active pane or that this is
unknown, so a failure reports the observed focus and arrivals. `Focused` needs every activation command accepted **and**
the read-back showing the pane active — a pane's `is_active` is per tab and cannot show a tab in front — so a refused
`activate-tab` or `activate-pane` is "not focused" whatever the read-back shows, said with WezTerm's refusal and the
observed state, the arrivals kept. Every layout spawn is preceded by a fresh listing of
the panes, the baseline that tells a lost spawn's own arrival from the panes already there; an unreadable baseline
refuses the Step before anything is asked of WezTerm.

**Escaping.** The login-shell wrapper writes a `'` inside a word as `'\''` for every spawn (ADR-0010's amendment);
the check no longer refuses a `command` holding `'`; NUL is still refused.

**The reference.** `gent spell new` writes the complete passive reference: every field, kind and placeholder, the
layout, focus and environment rules (a run's output goes to the transcript, a pane's stays in its pane), a commented
glyph and emoji palette marked not drawn by this version, and worked examples (a) and (b), each extractable as a
Spell file that checks clean and casts. The PR example's lookup and fetch are the user's own script; agentlemancer
never fetches.

**The observer reads options only (round 2, the operator's ruling OP-7 and OP-8 of 2026-11-12, after the desk's C7
capture failed).** The prompt forms above put a prompt in the agent's own argv, and the process table joins argv with
spaces: a prompt's words were read as the Harness's flags. C7 measured four dishonest Cards — an omp whose prompt held
`--print`, `--mode`, `-p` or `--no-session` had **no Card** while it lived (the exclusion read the prompt's marker word);
an opencode prompt `explain --session <a Dead Session's id> please` and an omp prompt `explain --resume <id> please` brought
that Dead Session's Card to life; and a Claude Code permission dialog dismissed with Escape stayed `Waiting` because the
transcript's ending read `[Request interrupted by user]`, not `… for tool use`. The operator authorized two rule changes
for this slice, and no third:

1. **End of options** — every argv reader of the observer (omp's exclusion `ps::is_excluded_process` with its callers, and the
   Session-id readers `opencode::session_in_argv` and `omp::omp_session_in_argv`) stops reading Harness options at the end
   of the options: after the first standalone `--` word after the executable (Claude Code, omp) and from the first
   `--prompt=` word on (opencode). The adapters place the prompt as the last argv word. A prompt's words are never a flag, a
   marker or a Session id; a hand-launched agent in those forms is fixed too. One pure function in core finds the boundary
   (`OptionsEnd::options`); the per-Harness shape lives in the crate that owns the Harness's reading, and core still learns
   no Harness argv. The boundary is searched only after the Harness's own executable (the first token whose final path
   component is `omp` or `opencode`), so a `--` or `--prompt=` word before it — a runtime's option, a word in a spaced
   install path — ends nothing; a row with no opencode executable token gets no boundary. The ps parsers are unchanged
   (still `args=`). Residual, said: a hand-launched `opencode --prompt <p>`
   (two words) has no boundary word, and a real option after the prompt word is no longer read (the Card then loses its
   argv hint and is named by the other channels, never fabricated).
2. **The bare interrupt ending** — Rule Tr's transcript reading (ADR-0040) accepts the user record `[Request interrupted by
   user]` (whole text, then `turn_duration`) as a second refusal text beside `… for tool use`. Same gates, same freshness,
   same `Idle · refused`; the reading, its word and its bounds are unchanged. See ADR-0040's note.

Everything else about recognition, exclusion, state, Done, attendance, liveness, lineage and the ledger is unchanged, and no
prompt is restricted beyond F64. C7 is re-captured against the built candidate at the desk.

**Consequences.** New one-way doors: the S2 field values (`at`, `direction`, `then`, `focus`), the percent range,
the pane command shape. No config key, CLI flag (no `gent summon --prompt`), persisted shape or data-dir file. The
observer changes are exactly the two above.

## Amendment 2026-11-12 — Arc 22 slice 2b: the Kept shell survives a Ctrl-C (OP-13)

**Status**: Accepted.

**Measured.** The operator's desk capture C4 (a private headless mux,
zsh 5.9.2) ran slice 2's kept form `/bin/zsh -l -i -c "'/bin/zsh' '-c' '<command>'; exec '/bin/zsh' '-l' '-i'"`: a
Ctrl-C while the Hosted command runs makes the outer interactive `zsh -c` abandon the rest of its `-c` text — the
`exec` included — and exit 130, and WezTerm's default `exit_behavior` (`Close`) closes the pane (3/3). The Kept shell,
which the arc asks for "after command exit", was lost exactly when a user interrupts a command.

**Decision.** The kept form's argv is exactly five words, the fifth single-quoting `<command>` by the shared
escaping rule (ADR-0010's amendment):

```text
/bin/zsh
-l
-i
-c
{ '/bin/zsh' '-c' '<command>' } always { exec '/bin/zsh' '-l' '-i' }
```

zsh's `always` block runs after the try block however it ended — a normal end, an error, an interrupt — so the
`exec` replaces the pane's own process (the same pid) with the interactive login shell. C4's follow-up measured it:
every original case unchanged, one Ctrl-C kept (3/3, and with `; echo after`), a double Ctrl-C kept (10/10), a trapped
INT kept. The close form, `exit_behavior` (never set by agentlemancer) and everything else of slice 2 are unchanged.

**The limit, said.** A Ctrl-C during the **first** login startup — before the `-c` text starts — ends the outer shell
with 130 under any form of the `-c` text; no wrapper reaches it without changing `exit_behavior`, which agentlemancer
never does. The reference's `then` comment and `docs/wezterm-notes.md` say so in the operator's words: "A Ctrl-C while your
login shell is still starting ends the pane before its command runs."

**Consequences.** The pane command shape (a one-way door of the slice 2 amendment) is this form from its first
release; slice 2's form never shipped. C4 passes only when re-checked through the built cockpit at the desk.

## Amendment 2026-11-12 — Arc 22 slice 3: metadata, the reference, the glyph and its fallback

**Status**: Accepted.

**Metadata.** `key` is an integer 1–9 (F66 otherwise, fatal): that digit casts the Spell (ADR-0058). Two or more
Spell files of the spells folder claiming one digit each get F67 at their `key` line, naming the others; neither is
cast by its digit or from the Spellbook. A claim counts only when the file reads. `glyph` is judged by ADR-0058's rule;
a refused glyph is F68 at its line, **not fatal**: the Spell stays castable and is drawn with ✧ U+2727, as is a Spell
without `glyph`. Every finding still makes `check` exit 1 (Q13). Executable Spells never claim a key.

**The check.** F66 is the pure fixed gate's; F68 is judged by the UI crate's `judge_glyph` (the width owner) from the
binary crate; F67 is computed over one scan of the folder — by `check` (every file, or `<file>`: the file itself
excluded by its lexical path, every other entry — a symlink alias included — competing; a draft outside the folder
against all entries), doctor, the Spellbook's catalog and every cast. A claimant's identity is its raw entry, never a
canonical path. The scan reads each Spell file once; a cast's definition and witness are that read's.

**Inputs.** Unchanged: S1's text and choices surface, asked by a digit exactly as from `S`.

**The reference.** `gent spell new` documents `key` and `glyph` with their rules, the palette states the slot, the
normalization and the refused kinds, and examples (a) and (b) carry `key = 1`/`🌿` and `key = 2`/`🔍`.

**Doctor.** A Spell file's row names its key (`key <d>` / `no key` / `key <d> (claimed twice)` / `key <n> (not 1-9)` /
`key invalid` / `key unread`) and glyph (`glyph <g>`, `glyph ✧ (none set)`, `glyph ✧ (its own is refused)` or `glyph ✧
(unread)`) in every row kind, a not-castable one included (`… — not castable: <K> problem(s); <key>, <glyph>`); a row
with only F68 stays castable and lists it.

## Amendment 2026-11-13 — Arc 22 slice 4's desk (OP-13): the Final focus is one activation, and `Focused` is said only after 15 samples

**Status**: Accepted.

Slice 2's Final focus ran `activate-tab` then `activate-pane` and read **one** listing back. With a GUI client attached that pair lost the focus in 20 of 20 desk runs while the single listing said the pane
was its tab's active one (upstream WezTerm #4390, #4693; without a client the defect never shows). The decision:

- **One activation.** `Mux::activate_spawned` and the new-tab follow make exactly one `wezterm cli activate-pane --pane-id <target>`; `activate-tab` is removed from both. No delay is added and no second
  activation is made.
- **A sampled read-back, off the UI thread, in three stages.** After an accepted activation the focus worker takes up to 15 samples 100 ms apart (no sample *begins* after 4 000 ms; each read keeps the adapter's own
  2 000 ms deadline, so the whole ends within 8 000 ms of the activation), each one `wezterm cli list` and one `wezterm cli list-clients`. **`Focused` only when every sample shows the pane its tab's active pane** and
  no client names another pane **of the target's own window**; `list-clients` only rules focus out, and a client naming a pane of *another* window is the state a cross-window raise exists to change, so it never blocks the
  request. Then the UI thread writes the raise request (unchanged) and later ticks report. A change or an oscillation is reported as what it is — lost after `k` of 15, late from sample `j`, flickering `c` times, a client
  elsewhere, or incomplete — in new transcript words (A27); the compact footer forms are unchanged. A refused activation takes one sample, as before, and is `NotFocused` whatever it shows.
  The sampling is not cancellable: `esc` is a stop between Steps and the Final focus follows the last, and quitting detaches the worker (read-only but for its finished activation).
- **Spell raise.** A cross-window Final focus's request is followed by what the client reports — `focus: WezTerm's client reports pane <n> focused — whether its window was raised is not observed`, or
  `focus: WezTerm's client did not report pane <n> focused — agentlemancer cannot raise a window itself` — exactly as ADR-0038's amendment of this date says; "raised" is said by nothing.

## Amendment 2026-11-15 — bugfix-3 slice 1 (#14, ruling H5): a client reading rules the Final focus out only when it persists

**Status**: Accepted. Supersedes, on these points only, the 2026-11-13 amendment above and
slice 4's A26/A27 and its aggregation of the samples, which are left as written.

With a `wezterm-gui` client attached, a split made right after its tab was read back "not focused: … it was not its tab's
active pane until read-back 2 of 15" while every listing showed it its tab's active pane: for the first ~0.1 s the client
still named the cockpit's pane of the same window, and the aggregation counted that sample as not shown (issue #14, 1 of 7
desk runs). The decision:

- **Two tracks, the listing first.** When the listing did not show the target its tab's active pane in every read-back,
  the listing alone decides, in the order and words above — none, lost after `k`, late from `j`, flickering — counting a
  sample whose listing showed it active as shown whatever its client said, so those words are true of every sample.
- **An unreadable read-back observed nothing.** It is neither "not its tab's active pane" nor a change, and the words
  above never count it as either. The readable read-backs are aggregated alone, with their counts and ordinals over the
  readable ones, and the clause says so and names the unread ones and the last reason: `… ; counting only the <m> of <n>
  read-backs that could be read (<u> could not be read: <why>)`, or, when every readable one showed it active with its
  client agreeing, `every one of the <m> of <n> read-backs that could be read showed it its tab's active pane, but <u> could
  not be read: <why>`. Such a reading is never `Focused`. All read-backs unreadable, or none unreadable, read as before.
- **The client decides only when the listing showed it active in every read-back**, and rules the focus out only when its
  reading persists: a client that names another pane of the target's window only in a **leading** run of read-backs and
  then agrees to the last is **`Focused`** (with all 15 taken; fewer is `Incomplete`, as before). A client that names
  another pane to the last read-back reads `it was its tab's active pane in all <n> read-backs, but its client showed pane
  <o> of its window in every one` / `… from read-back <j> to the last`; one that left again after agreeing reads `… but its
  client showed another pane of its window in <e> of them and changed <c> times`. A refused activation's lone sample with a
  client elsewhere reads `it is its tab's active pane, but its client shows pane <o> of its window`.
- **Unchanged**: the per-sample classification (a client only counts when it names another pane of the target's own
  window), one `activate-pane` and no `activate-tab`, 15 read-backs 100 ms apart within the 4 000 ms start bound, a
  refused activation `NotFocused` whatever the read-back, the raise request and its report, bridge v5. Nothing says
  "raised".
