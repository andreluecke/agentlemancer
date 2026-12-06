# QA: driving a live agentlemancer in a sandbox

The end-to-end journeys (`crates/agentlemancer-e2e/tests/`) assert what we already thought to ask.
This page is about the other half: **an adversarial pass over a live agentlemancer after a change lands**,
by a person or by the `qa-adversary` agent, looking for the places where the sidebar and the
promise disagree.

The tool is `gentle-qa` — a tests-only fixture binary in `crates/agentlemancer-e2e` that packages the
journeys' harness (`agentlemancer_e2e::playground`) as a sandbox you can bring up, poke at across many
separate commands, and tear down. It is **never shipped and never installed**: the crate is
`publish = false`, and nothing outside it depends on the binary.

## Running a QA session by hand

**What it needs:** the same programs as the end-to-end journeys — a nightly `wezterm` and
`wezterm-mux-server` from one installation ([docs/wezterm.md](wezterm.md#what-agentlemancer-needs-from-wezterm)), found through
`AGENTLEMANCER_E2E_WEZTERM_DIR`, then `PATH`, then `/Applications/WezTerm.app` on macOS — and
`/bin/zsh`. Without the pair, `up` stops and names where it looked. `gentle-qa` starts its own
`wezterm-mux-server` on a private socket; it never touches a WezTerm you are running.

Without WezTerm on the machine, use the e2e image, which carries a nightly WezTerm and has already
built the workspace, `gentle-qa` included, and run the commands below in its shell:

```bash
docker build -f docker/e2e.Dockerfile -t agentlemancer-e2e .
docker run --rm -it agentlemancer-e2e bash
```

The session, on the machine or in the image:

```bash
export PATH="$HOME/.cargo/bin:$PATH"
cargo build --workspace                  # the agentlemancer under test
cargo build -p agentlemancer-e2e --bin gentle-qa  # the driver

S=$(./target/debug/gentle-qa up --agents 2 --dead 1 | tee /dev/stderr | head -1 | cut -d' ' -f2)
./target/debug/gentle-qa screen --session $S
./target/debug/gentle-qa keys   --session $S j j enter
./target/debug/gentle-qa agent  --session $S <agent-pane> permission
./target/debug/gentle-qa screen --session $S --wait-for "Waiting"
./target/debug/gentle-qa doctor --session $S --explain qa-1
./target/debug/gentle-qa down   --session $S
```

`gentle-qa --help` is the full command line. The shape of it:

| command | what it does |
|---|---|
| `up [--agents N] [--dead N] [--portal] [--cols N --rows N] [--timeout-ms N] [--theme <name>] [--tier ascii\|unicode\|nerdfont] [--per-state true\|false] [--theme-line '<raw toml line>']... [--no-color]` | builds the whole world and leaves it running; prints the session file every other command takes |
| `screen --session <f> [--pane <id>] [--wait-for <text>] [--escapes] [--timeout-ms N]` | the pane map, then one pane's visible text; `--wait-for` polls instead of sleeping; `--escapes` returns raw SGR/ANSI instead of plain text |
| `keys --session <f> <keyspec>...` | a keyspec to the **sidebar only**, in one write |
| `click --session <f> <row> [--col N] [--right] [--ctrl]` | a synthesized SGR mouse click on the **sidebar only**, in agentlemancer's own 0-based cells |
| `focus --session <f> --lost\|--gained` | one terminal focus-report (`CSI O` / `CSI I`) to the **sidebar only** |
| `activate --session <f> --pane <id>` | focuses one pane (`wezterm cli activate-pane`) — the gesture **touch-to-target** observes, and **not** the same thing as `focus` |
| `spawn-pane --session <f> [--kind shell\|editor\|busy]` | one bystander pane with no agent in it — the material a cast's eligibility rule permits or refuses |
| `agent --session <f> <pane-id> <command>...` | one scripted line to a **stub Harness's** pane, from the stub's own vocabulary (claude: `prompt <text>`, `busy <text>`, `tool <name>`, `ask`, `permission`, `burst <n> <name>`, `screen <path>`, `wipe`, `end`; opencode and omp: `end`) |
| `spawn-agent --session <f> [--harness claude\|opencode\|omp] [--dead]` | one more stub Session; `--dead` is claude-only |
| `spawn-agent --session <f> --harness opencode --session-id <existing-id>` | a **second** opencode process naming an *existing* Session — the Contested shape |
| `spawn-agent --session <f> --detached` | a claude-style stub with **no pane and no tty** — the Detached shape |
| `doctor --session <f> [--explain <prefix>]` | the real `agentlemancer doctor` against the sandbox |
| `down --session <f>` | closes every pane, stops every detached agent, stops the mux server, removes the tree |

Notes that matter in practice:

- **`up` returns a settled playground.** Every Card it created has been confirmed through
  `doctor` — a live claude Session at `Idle`, a `--dead` one at `Dead` — so the first screen you
  read is not a transient.
- **The sidebar can say `Done` where `doctor` says `Idle`, and that is the design.** `Done`
  (`ADR-0029`) is a turn-end edge the user has not looked at, judged against the running
  sidebar's own delivery watermark. `up` prompts each live claude stub after the sidebar's first
  frame, and `agent <pane-id> prompt <text>` ends a turn the same way, so the sidebar can draw that
  Card as `Done` — under NEEDS YOU and under its worktree — while `doctor`, a fresh process whose
  watermark is its own high-water point (`crates/agentlemancer/src/doctor.rs`), reads the same turn as
  `Idle`. In this headless mux `list-clients` lists no client, so only a completed Jump clears a
  `Done` (J22, `crates/agentlemancer-e2e/tests/done_seen_journey.rs`).
- **A Dead Card here really died.** `--dead` starts a stub, prompts it, and ends it; nothing writes
  `state.json` behind the running agentlemancer's back, so nothing agentlemancer does later can quietly undo
  it.
- **The stub can draw a screen, and that is now a state.** `agent <pane-id> screen <path>` `cat`s a
  file onto that stub's own pane and emits **no hook event at all**; `agent <pane-id> wipe` clears
  it again. That is the whole input to screen corroboration (`ADR-0013`, now a pick of the rule
  engine, `ADR-0030`): copy
  `docs/captures/2026-08-11-claude-permission-dialog.txt` (or just the dialog block of it) into the
  sandbox, draw it, and the Card must read `Waiting · screen` within a tick — draw anything else,
  or wipe it, and it must go straight back to `Unknown` with nothing sticky left behind. Note that
  `up`'s claude Sessions are `Idle`, not `Unknown`, so a Card that is *already* stated will not be
  probed at all: the interesting Card is one whose state no hook has claimed.
- **`keys` is one write.** `keys c c c` is a burst; three `keys c` invocations are three spaced
  presses. That distinction is a probe, so it is under the driver's control rather than hidden.
- **Nothing sleeps.** `--wait-for` polls to a deadline and, on a miss, exits non-zero *and prints
  the last screen it saw* — which is usually the finding.
- **`--cols 30 --rows 24`** brings the whole playground up at the narrow floor
  (`agentlemancer_ui::render::MIN_WIDTH` is 30). Below 30 the renderer's own module docs say what stops
  being promised.
- **`--theme`/`--tier`/`--per-state` write `[theme]` into the sandbox's own `config.toml` before the
  sidebar spawns** (`ADR-0014`), one key per flag given. `--theme` is written **verbatim**, on
  purpose: `up --theme bogus` is how you drive agentlemancer's `[theme]` carve-out (`ADR-0014`'s
  Consequences) — the **cosmetic table** in `config.toml` that does not
  refuse to start on a bad value. A bogus theme
  name (or tier, or a `per_state` of the wrong type) falls
  back to that key's own default, raises a standing notice naming the rejected value and the
  accepted set, writes the same to stderr, and the sidebar starts anyway — `agentlemancer doctor`'s
  `theme.setting` row prints the refusal in the loader's own words (its `theme.loaded` row stays
  for a recognized theme whose file fails its own checks). `--theme-line '<raw toml line>'`
  (repeatable, appended verbatim after `--theme`/`--tier`/`--per-state`) reaches the two shapes
  those three flags cannot spell: a wrong TYPE for a known key
  (`--theme-line 'per_state = "true"'`) and an unknown key inside the table
  (`--theme-line 'contrast = "more"'`) — both degrade the same way.
- **The words follow `[theme] mode` (`ADR-0051`).** `mode = "immersive"` (the default, also when
  the key is absent or invalid) speaks the necromancer words every doc, ADR and identifier uses;
  `mode = "plain"` the plain ones (start, resume, go to, bring here, quit, hide, show, project,
  parked) and the plain look. Choose it with `--theme-line 'mode = "plain"'`, or for every
  playground of a shell with `AGENTLEMANCER_E2E_PRESENTATION=plain|immersive` (the tests-only
  injection the e2e harness and `up` both read; any other value fails `up`);
  `--theme-line 'mode = "pirate"'` drives the invalid-mode notice `invalid theme mode; using
  immersive`. A `[lexicon]` table, which chose the words before `ADR-0051`, is no longer read: it
  is reported like any other unknown key. **What a mode may never change is what
  agentlemancer observes or writes**: identifiers, `state.json`, the hook wire format, the `gentle`
  subcommand names and `doctor`'s own row labels are the same bytes in both — a QA run that finds
  `plain` altering any of those has found a defect, not a feature. **Every other table in
  `config.toml` still refuses to start on a bad value**, which is what the sidebar's own pane not
  being `agentlemancer` run directly is for: the private mux tears a pane down the instant its process
  exits (there is no attached GUI client for `exit_behavior` to hold it open for), so the pane's
  real owner is a shell that runs agentlemancer, prints its exit status, and only then takes over — a
  startup refusal on, say, a bogus `[programs]` path or an unrecognized `hints` value stays on
  screen and readable with `gentle-qa screen` instead of the pane vanishing out from under you.
- **`up`'s own readiness wait recognizes a standing notice, not just the ordinary footer hint.**
  A bogus `--theme` value means the footer's text line reads `theme refused` forever, and an
  invalid mode or an invalid `[theme.harnesses.*]` field stands in the
  footer the same way — nothing in the sandbox ever clears the notice — so waiting for the literal
  "q quit" hint alone would time out even though the sidebar came up fine (before this,
  `up --theme bogus` could not *succeed* at all). `Playground::furnish` accepts any of
  them: the "*table* refused" tail every `CosmeticRefusal` summary shares — never a hardcoded table
  name — and the presentation and customization notices (`footer_is_ready` in
  `crates/agentlemancer-e2e/src/playground.rs`, held to the built binary's own words by
  `crates/agentlemancer/tests/immersive_config.rs`).
- **Motion in the playground (`ADR-0054`), immersive only.** Every motion starts
  from a real outcome or real time, never a key that exists for QA. The effects play on the
  agent's own row when the world changes. Make an agent ask with `agent <pane> permission` to get
  needs-you, or finish a turn with `agent <pane> prompt "…"` to get done, then Slay with `x` and
  Bury with `b`. Each lasts under a second, so catch it with `screen --escapes` in a loop. The
  mascot sits in the list's empty bottom-left corner. It needs a 14 × 7 room with one clear row
  above it, so a short or crowded pane draws none. A bout comes only after one minute with no key
  while the pane has focus: send `focus --gained`, touch nothing for 60 s, and its speech names
  only what is true. The title screen shows only while the first gather is outstanding, which a
  playground passes in under a second. To hold it, run a second agentlemancer in the sandbox whose
  `PATH` puts a `wezterm` shim first that blocks `cli list` until a gate file exists. J52 does the
  same (`crates/agentlemancer-e2e/tests/immersive_idle_journey.rs`). `[list] animation = "off"`
  (`--theme-line` cannot write it; edit the sandbox's `config.toml` and restart the sidebar) stills
  every one of them and leaves their static equivalents.
- **`--no-color`** sets `NO_COLOR=1` in the sidebar pane's own environment only (never the shared
  sandbox environment every child gets). `crossterm` (agentlemancer's own terminal backend) honours
  `NO_COLOR` itself — confirmed live: `screen --escapes` on a `--no-color` sandbox returns zero SGR
  bytes where the same screen without the flag returns truecolor codes for every state glyph and
  selection tint.
- **`screen --escapes`** is how you see what `--no-color` (or a theme) actually did to the pixels: a
  selected Card's row is washed with `surface.selection` while the sidebar's pane has focus and
  `surface.selection_idle` while it does not (`ADR-0014`) — a difference invisible to plain
  `screen`, since the row's *text* never changes, only its background. `gentle-qa focus --lost` /
  `--gained` is what flips that state to look at.
- Several playgrounds can run at once: each has its own temp root, its own socket, and its own
  session file, and they cannot see each other.
- **The stub fixtures cannot drive the native-title reading.** The claude/opencode stub
  Harnesses (`Playground::spawn_agent`) never write a Claude Code `ai-title`/`custom-title` record
  to their fake `claude_home` — only the real Claude Code CLI does. So the title-scrub
  regression (a raw `ESC` in a native title reaching agentlemancer's own `OSC 0`) is not live-drivable
  through this playground today; it can only be exercised against a real `~/.claude` install. A
  fixture that writes one is a plausible future addition, not implemented here.

## The Finder's query surface (`ADR-0016`)

`f` (or `F` for a scoped Finder) plus `keys` reaches the whole query surface: facet terms
(`st:waiting`, `-b:buried`, `c:proj` — `:` and `-` are not key names, so they survive a keyspec
untouched), free text, the `n of m` count, and the `match`/`age` sort toggle (`ctrl-s`, or a click
on the indicator once `screen` has told you which column it is drawn at). Nothing about it needs
`spawn-agent`'s two extra flags below; it is reachable with `up`'s ordinary panes alone.

What to try, each stated as a promise to check rather than a command to run:

- **A query that matches nothing** (`keys <something no title, folder, or alias contains>`) must
  read `0 of m` — never `0 of 0`, which would mean the count forgot what the scope was before the
  query narrowed it, and never a blank list with no count at all, which would read as "we have not
  looked" rather than "nothing matched."
- **A facet with a typo** (`keys "st:zebra"`, `keys "a:soon"`) is a **registered** key with an
  **impossible** value — it must narrow to zero (drawn in the danger colour on the query line, not
  silently ignored, which would widen the result set to answer a question nobody typed) and must
  never be treated as a parse error that refuses the keystroke. Its negation
  (`keys "-st:zebra"`) is the mirror check: it must match *everything*, because negating "matches
  nothing" is "matches everything."
- **`ctrl-s` with an empty query** (no free text typed, whether or not a facet term is) must be a
  spoken refusal — `ActionOutcome::Unavailable`, not a silent no-op — because with nothing to be
  relevant to, `match` and `age` agree, and a control that changes nothing while claiming to toggle
  is a lie of its own kind (Step 3 of the adversary's charter, "Make refusals mute," applies to
  this key as much as to any card action).
- **`enter` on a Raised row and on a buried one** are different verbs, and the key line names the
  one `enter` is about to perform *before* it is pressed: Jump-and-close on a row with a Card
  already (`◐ … · raised`), Raise-and-stay-open, repeatable, on any other (Bury a Card with `b`
  first to get one; a `spawn-agent --dead` Card is still Raised). A Finder that closes regardless
  of which row `enter` acted on, or one that never closes even on a Raised row, is a defect either
  way — the Raise case's whole point is showing the badge the keystroke just earned on the row the
  user is still looking at, which a closed overlay cannot do.
- **A Finder left open across a tick while a folder is deleted underneath it** exercises the
  enrichment seam directly: a Catalog-only row's `folder exists?`/`which repository?` probe is
  budgeted and cached per opening, and a probe that lands **between** two keystrokes must not
  reorder anything the caret is not touching, only change what a row says about itself
  (`Enrichment::record`/`publish`'s two-stage split). `rm -rf` a Catalog-only Session's folder
  inside the sandbox's own temp tree (never anywhere else — see the isolation table below) while
  the Finder sits open on a query that includes it, and watch: the row should keep its place until
  the next keystroke, then wear a dim "no folder"/"no crypt" marker once one lands — never vanish,
  never jump, never claim the folder is there when it is not.

The one trap worth naming explicitly: a **bare** free-text keyspec word that happens to spell a
named key (`up`, `down`, `tab`, `enter`, `esc`, `space`, `backspace`, `left`, `right`,
`shift+up`/`shift+down`) decodes to that key, not to itself — `keys clean up` sends the six letters
of `clean` and then the UP ARROW, never the word "up" (`gentle-qa --help`'s `keys` entry has the full
list; `lit:up` is the way out). This is a fact about the *driver*, not about agentlemancer, but it can
manufacture a false negative on its own: a probe that types `up` as a search word and reads only
the count, never the query line (`> <text>`) it should have appeared on, can miss the arrow key
having moved the selection instead of the query having grown.

## Spell-targeting: the destination flow (`ADR-0017`)

`ctrl-t` in the Finder **arms** the selected Session (`ctrl-t` on a sidebar Card, or a second click
on the selected Card, arms too — `ADR-0025`, `ADR-0035`); the next pane the user focuses — or picks — is where it goes. The
arrival takes that pane's spot and its occupant is **Banished**. Two driver commands reach it:
`activate` (the touch) and `spawn-pane` (something to touch).

```bash
./target/debug/gentle-qa spawn-pane --session $S --kind shell    # a costless destination
./target/debug/gentle-qa spawn-pane --session $S --kind editor   # `cat` — must be refused, by name
./target/debug/gentle-qa spawn-pane --session $S --kind busy     # `sh` + `sleep` — refused, naming both
./target/debug/gentle-qa keys       --session $S f
./target/debug/gentle-qa keys       --session $S ctrl+t
./target/debug/gentle-qa screen     --session $S --wait-for "armed"
./target/debug/gentle-qa activate   --session $S --pane <id>
```

**`activate` and `focus` are two different things and the difference is the whole point.** `focus`
delivers a *terminal focus report* to agentlemancer's own stdin — whether the sidebar is highlighted.
`activate` changes which pane is its **tab's** active pane, which is what `wezterm cli list` reports
as `is_active` and what agentlemancer reads on the next tick. A finding about one is not a finding about
the other.

What to try, each stated as a promise to check rather than a command to run:

- **`ctrl-t` arms and does not close.** The banner reads `armed <title>`, the query the user typed
  is still there, and the rows are still filterable. A Finder that closed on arming would have
  broken the pair use case the whole feature exists for (cast A into pane 1, then B into pane 2).
- **`ctrl-t` on another row re-arms.** One armed Session at a time, never a queue.
- **`esc` peels one layer per press**: picker → armed → plain Finder → closed. Two layers on one
  press is a defect. So is an `esc` that disarms *and* keeps the picker open.
- **A cast at an ineligible pane is refused naming the program, moves nothing, and stays armed.**
  After `spawn-pane --kind editor`, `screen --wait-for 'cat'` must find the program's own name in
  the footer; the pane map must show nothing moved; the banner must still read `armed`. A refusal
  that says only "not eligible" is a defect, and so is one that disarms.
- **`--kind busy` names the *job*, not the tty.** What a cast would **hide** is what gets named:
  `sleep`, not the `sh` around it, and not a prompt helper like `gitstatusd` — neither of those is
  what a Banish would put out of sight. Among several *jobs* agentlemancer still names them all, because
  it reads a tty's process set and never its foreground process group; a refusal that picks one job
  out of two is a guess and is a defect.
- **An idle powerlevel10k pane must be castable.** On a real machine every tty carries several
  `zsh` processes plus `gitstatusd`; a build that refuses those panes refuses *every* pane. There
  is no `gentle-qa` way to reproduce that shape live (see the instrument gaps below) — it is pinned
  from captured `ps` output instead — so a live refusal naming `gitstatusd` is a defect worth
  filing even though this section cannot manufacture one.
- **A cast at an agent's pane depends on whether that Session is Raised.** Cast at a live stub's
  pane: it must be permitted, and the displaced Session's Card must wear `shadowrealm` afterwards
  (that badge *is* the way back, and its absence would mean a running agent hidden with no handle).
  Bury that Session first and the same cast must be **refused**, naming its Harness.
- **A cast never becomes the Portal.** After a cast, `doctor`'s Portal rows must say exactly what
  they said before it. A cast is one shot; if it wrote `portal.json` every later arrival would land
  in a pane nobody designated.
- **Focus follows the cast**, and the arming clears while the Finder stays open — so a second
  `ctrl-t` needs no reopen.
- **The picker is a mode, not a stack.** `enter` while armed opens the pane list *inside* the
  Finder; typing must be `Ignored` there (the query is not editable while its rows are off screen),
  `j`/`k` must step, and neither agentlemancer's own pane nor one in the Shadowrealm may be offered.

**The driver limit worth knowing before you file a cast failure** (measured 2026-08-15 in a private
headless mux): `wezterm cli split-pane` answers `No space for split!` once the anchor pane is too
narrow to halve — an 80-column window runs out at the **third** split, leaving panes 1–4 columns
wide. A playground accumulates panes, so a cast late in a session can fail for room rather than for
anything about the cast. Two things it is easy to mistake this for, both ruled out by the same
probe: a **gone `--cwd` does not fail** (WezTerm falls back silently), and the login-shell wrapper
spawns cleanly. Spawn the playground with `--cols` wide enough, or `down` and come back up, before
concluding agentlemancer refused something.

**Five instrument gaps this section cannot reach**, named rather than worked around: there is no
way to write a **hostile native title** (a title carrying a raw `ESC` or a bidi override) into a
stub Session's store, no way to **close one bystander pane** without `down`, only **one shared
playground folder** (a probe needing two `cwd`s makes its own subdirectory), no way to build a
**multi-pane tab or split** — which blocks live testing of split-sibling auto-activation and
same-tick churn collisions, both of which touch-to-target's churn rule exists for — and no way to
spawn a **lone helper-like process** in a pane, so the "a prompt helper alone is still refused"
half of Card-or-costless is verified at unit level only. None was needed to settle the gone-folder
investigation; all five are on the standing `gentle-qa` gap list.

**The trap worth naming explicitly, and it is not a defect:** activating a pane that was *already*
its tab's active pane when the Session was armed does nothing. `is_active` is **per tab** and no
`wezterm cli` field names a window's active tab (`ADR-0005`'s spike), so agentlemancer cannot know
which tab-active pane a person was looking at and deliberately ignores all of them. A probe that
arms while pane 5 is active and then "touches" pane 5 is testing the ignore rule, not the cast. Use
a pane in a tab of its own, activated after the arming — which is what `spawn-pane` gives you.

## Two shapes `gentle-qa` cannot fabricate by driving keys alone

`spawn-agent`'s two extra flags exist because Contested and Detached are facts about **how many
processes the world runs for a Session, and how it is attributed** — nothing a key press or a
scripted stub command can produce. `up`/`spawn-agent`'s ordinary panes only ever start one process
per Session, in one pane, on one tty, so these two shapes need their own machinery.

**`--harness opencode --session-id <existing-id>`** starts a *second* opencode process whose argv
carries `--session <existing-id>` — exactly the shape the first process for that Session already
has. Two panes now each run a process the argv channel ties to the one Session
(`opencode::session_in_argv`, `ADR-0002`'s 2026-08-09 addendum), which is `reconcile`'s Rule C, the
**Contested** badge: the Card names both panes, and Jump, Call and Slay all refuse rather than
guess which body is real. `<existing-id>` must already be a Session this sandbox's own Catalog
knows about — `spawn-agent` checks with `agentlemancer doctor` before starting anything and refuses a
typo rather than silently starting a pane that names nobody, mirroring the production guard
`session_in_argv`'s own docs state: "a session id matching no Catalog Session contributes
nothing". opencode only, and this is not an oversight: Claude Code is deliberately excluded from
argv attribution (`ADR-0002` addendum, point 4) because `claude --resume <id>` forks a new Session
id, so the id on its command line names the *predecessor*, never the running process.

**`--detached`** starts a claude-style stub with **no pane and no tty at all** — a plain
process, started directly rather than through `wezterm cli spawn`, the only way to get one with no
pane. It execs through the same `claude`-named interpreter symlink every other stub uses, so
`agentlemancer_agents::recognition::recognize_agent_process` still recognizes it and `agentlemancer::gather`'s
tty-less widening still carries it into a tick's snapshot; `spawn-agent` then writes a
`claude_home/sessions/<pid>.json` status file itself, naming that same pid, which is what gives
`reconcile`'s Rule L1 a claimed pid to confirm — the same corroboration a real detached Claude Code
process leaves behind. No pane is ever claimed for it: it is never started inside a pane, so it has
no `$WEZTERM_PANE` to (mis)report in the first place. The result is `reconcile`'s Rule Dt, the
**Detached** badge: alive with no terminal of its own, Jump and Call refused, and liveness that
depends on L1 alone. It idles harmlessly in a sleep loop until `down` sends it `SIGTERM` — never a
raw `kill`, and never left running past `down`.

Both are recorded in the session file the same way panes are, so `down` cleans them up with the
identical identity-checked discipline it already gives the mux server (below): a pid is signalled
only after this invocation's own reading of the process table proves it is still the process
`gentle-qa` started, never a reused pid that now belongs to something else.

## Isolation — what it can and cannot touch

`gentle-qa` inherits every mechanism `crates/agentlemancer-e2e/src/lib.rs` documents as the prime test rule,
and adds two of its own because this code runs from a shell rather than from `cargo test`:

| door | closed by |
|---|---|
| the running WezTerm | a private `wezterm-mux-server` with its own socket in a temp dir; `$WEZTERM_UNIX_SOCKET` points every child there |
| `~/.claude`, opencode's files | `$HOME`, `$XDG_DATA_HOME`, `$XDG_CONFIG_HOME` rebound into the temp tree |
| agentlemancer's data dir | `$AGENTLEMANCER_DATA_DIR` names a directory inside it |
| the ambient environment leaking any of that back in | every child starts with `env_clear` and an explicit environment |
| a socket that is not ours | `up` refuses to continue unless the mux answers with **exactly one pane** — the shape only a freshly started private server has. Nothing is spawned, sent, or signalled before that check passes |
| a mistyped `--session` deleting the wrong tree | `down` refuses any root that does not carry the `.agentlemancer-qa-playground` marker this tool wrote |
| teardown signalling a process that is no longer ours | a pid recorded in a file is a reusable name, so `down` **asks the pid who it is first**: it signals only when that process's own command line names this playground's `--config-file <root>/wezterm.lua`. A stranger, or a pid that cannot be identified at all, is left alone and named in the report; the panes are still closed and the tree is still removed |
| the same, for a `--detached` process (no pane to close it through) | the identical discipline, against the exact command line `spawn_agent_detached` started it with (`playground::classify_by_command_line`, `classify_mux_command`'s own generalization); a stranger or an already-gone pid is left alone and named in the report |

On top of those, every attaching invocation canonicalizes the recorded root, checks the marker,
checks that the binaries the session file names are still executables, and runs
`playground::assert_sandboxed` — which re-verifies that `$HOME`, `$XDG_*`, `$AGENTLEMANCER_DATA_DIR` and
`$WEZTERM_UNIX_SOCKET` all resolve inside that root, refusing before anything starts if one does
not. It exists to make a future regression in the environment builder loud instead of silent.

`down` is the one command that opens a playground **without** the mux-liveness probe, deliberately:
a playground whose server has already died is exactly the one whose temp tree still needs removing,
and a `down` that refused to open it would strand that tree with no command able to reach it. Every
other guard still applies.

**The one thing that is not isolated is the machine's process table.** `ps` is global; agentlemancer
reads it, so `gentle-qa doctor` lists real agents running on the developer's own machine. They can
never become Cards — the Catalog and the event log are both inside the sandbox — but they are
visible, and a QA report should not treat them as findings.

## Running the QA adversary

**When:** after a change lands — a feature, a fix that touches what the sidebar says or does — and
the ordinary gate is green (`cargo check --workspace --all-targets`, `cargo test --workspace`,
clippy at zero warnings, `cargo fmt`).

**How:** the adversary is a Claude Code subagent whose charter is
`.claude/agents/qa-adversary.md`. From a Claude Code session in this repository, ask for the
`qa-adversary` agent with one paragraph on what changed and which acceptance features it touches;
the repository is built, and it brings up its own playgrounds with `gentle-qa`. A person can follow
the same charter by hand.

It reads `CONTEXT.md` and `docs/acceptance/*.feature` as the promise, explores a live sandbox, and
returns numbered findings — each with the promise it breaks, the screen text that contradicts it,
and an exact `gentle-qa` reproduction sequence — followed by the list of promises it verified clean.

What to do with the result:

- A **high** finding (agentlemancer stated something false, acted twice, or disturbed the observed)
  blocks the change. Turn the reproduction into a journey or a unit test *first*, then fix it.
- A **medium** or **low** finding that is not fixed with the change becomes an issue, so the list of
  known defects stays honest either way.

### How much the adversary is actually contained

Be precise about this, because the charter's guarantees are of two different kinds:

- **Enforced by tooling.** The adversary has `Bash`, `Read` and `Grep` and *no* writing tools, so it
  cannot edit the repository through Claude Code's own tools. And everything it does *through
  `gentle-qa`* is contained by the guards above: the private socket, the cleared environment, the
  re-checked sandbox, the marker-gated removal, the identified pid.
- **Instructed, not enforced.** `Bash` is a general shell. The charter tells the agent never to run
  raw `wezterm cli`, never to touch `~/.claude`, never to `pkill`, and never to write outside the
  playground — but that is an instruction the agent follows, not a wall it cannot cross, and a
  shell can write files as easily as an editor can.

If that gap matters for how you run it — an unattended run, a shared machine, a session you
will not be reading as it goes — give the adversary a **`Bash` permissions allowlist** in
`.claude/settings.json` (`cargo build`, `cargo test`, `./target/debug/gentle-qa …`, `git log`, `grep`)
rather than relying on the prose. The charter says the same thing in its own words, so an agent
reading only the charter is told the truth about its own containment.

## Instrument artifact: a free-text Finder query can match the playground's own path

Found during an early QA pass, and recorded so a later audit does not file it as a Finder defect.

Every stub Session in one playground shares **one folder** (the gap this document already names),
and `RowFacts::folder` is one of the four haystacks `agentlemancer_core::finder::evaluate` legitimately
searches. `gentle-qa up` names its playground root `agentlemancer-qa-<random>`. So when the random suffix
happens to contain the query as a substring — e.g. querying `qa-2` against a root named
`agentlemancer-qa-2IjpGN` — **every** row matches, because every row shares that one folder, and the
Finder is behaving exactly as `ADR-0016` specifies.

Before filing a surprising "this query matches everything", check whether the query is a substring
of the playground's own root path. Re-run with a query that cannot collide (the observed case
resolved cleanly: `qa2` and `zzzznomatch` both gave `0 of 3`, and a non-colliding root gave
`1 of 3`).
