# What the list shows, and how it looks

Decisions: [ADR-0029](adr/0029-done-and-seen.md) and [ADR-0041](adr/0041-unread-and-the-shimmer.md)
(Done and unread), [ADR-0033](adr/0033-the-cockpit.md) (zoom),
[ADR-0034](adr/0034-pane-preview-and-pr-facts.md) (preview and pull-request facts),
[ADR-0035](adr/0035-one-row-grammar-and-the-worktree-cells.md) and
[ADR-0037](adr/0037-layout-flow.md) (layout by width),
[ADR-0048](adr/0048-github-enterprise-hosts.md) (GitHub Enterprise hosts),
[ADR-0051](adr/0051-presentation-theme-mode.md) (the two presentations),
[ADR-0052](adr/0052-character-sheet-and-journal.md) (the character sheet),
[ADR-0054](adr/0054-motion-title-footer-mascot-reading-progress.md) (motion).

## States, unread and Done

Every Card shows one of six states: Dead, Busy, Waiting, Idle, Unknown, Done. A state is never guessed:
Unknown means the agent is alive but the signals do not decide. Badges such as `shadowrealm` (its pane
is out of sight) say where an agent is, never what it is doing, so a Waiting agent in the Shadowrealm
still reads Waiting.

**Done** (`✓`) is the odd one of the six. It is not a claim about the agent, which is simply Idle, but
about *you*: a turn finished that nobody has looked at since. Reading it clears it: click either of its
rows, or `enter` (Jump) on it, and it reads Idle again. A pane WezTerm merely shows does not count. Until
then the agent's title is bold, as is every agent that entered Needs you since you last clicked it. Missing
a Done is the failure chosen on purpose: a restart never shows again one you already looked at.

The `NEEDS YOU` header shimmers while anything is in it, and a Busy agent's glyph turns while it works;
`[list] animation = "off"` stops both, and every motion [below](#motion). The list's first line counts
what the viewport may not show, `◆n ✓m`: n Cards waiting for you, m finished and not yet seen. While `.`
hides the Dead agents, that line also says `k dead hidden` at its right end.

The Needs you and Working sections above the projects list a copy of each agent that waits for you and
each that runs; `[list] sections = "hidden"` leaves them out.

## Layout by width

There is one row grammar at every width, and the width alone decides the layout, however the pane got
wide:

- below 80 columns, the sidebar;
- from 80 columns, the list spans the width, up to 92 columns;
- from 105 columns, the **detail** of the selected row appears beside the list: one fact per line below
  125 columns, and from 125 a boxed, curated pane. For a worktree it shows status, changes, agents and
  places; for an agent, its state and a preview of its screen; for a project, its path and what needs
  attention. The actions on it are keys you can also click.

`z` zooms agentlemancer's own pane to its whole tab (`wezterm cli zoom-pane`, on its own pane only) and
back. A hand-dragged split works too. Anything WezTerm does that unzooms the tab (a Summon or a Call into
it, a Jump within it, a split) gives the sidebar back without a keystroke.

`i` (`I` on an agent) shows every fact agentlemancer has about the selected row.

### The preview

For a living agent the detail ends in a **preview**: a monochrome tail of its pane's screen, read about
twice a second only while it is drawn. Every row of it is drawn inert: the other program's bytes cannot
send instructions to your terminal ([ADR-0026](adr/0026-inert-terminal-boundaries.md)).

### Pull requests and checks

A worktree's detail and its `i` overlay show its **pull request** and its **checks**. They are asked,
read-only, through your own `gh`, for the GitHub repository git says the branch pushes to: never a write,
never a fetch. When `gh` cannot say, they read `Unknown` with the reason. Every worktree row the list draws
is asked about, at every width.

- `[github] pull_requests = false` turns this off: no `gh` process is ever started, and the cells read
  git alone.
- github.com is always asked. A GitHub Enterprise Server host is asked only once it is listed in
  `[github] hosts`; a push remote on any other host reads `Unknown`, and `gh` is never run for it.

## Two presentations

`[theme] mode` chooses both the look and the words, read once at start: `"immersive"` (the default) or
`"plain"`. The palette (`name`), the glyph `tier` and `per_state` are independent of it.

Both presentations leave one blank line between NEEDS YOU and WORKING and before the divider, and grow
the selected Waiting, Done or Busy row's second line with the Session's vitals from the
[ledger](ledger.md): `Lv` (turns), `HP` (context left) and the cost in immersive; `turns`,
`context left` and `cost` in plain. A piece is shown whole or not at all, and `… I` says one was left
out. An unknown value reads `?`, an estimate `~`, and the context window Claude Code is assumed to have
`*`.

Immersive also tints the section headers into bars, draws a Waiting agent's state glyph as `!`,
gives the selected row a static glow with a `▌` edge, and draws the [Spell bar](spells.md#the-spell-bar)
in the footer.

### The character sheet

In the immersive presentation a selected agent's detail is its **character sheet**:

- a portrait (the Harness's `avatar`, in half blocks, or a text box in the ASCII tier) beside its class,
  state and level;
- its health bar (context left, filled to the nearest cell: a five-cell bar is full from 90 % and empty
  below 10 %, with the number always beside it) and gold (cost);
- its Stats: a two-column table from 80 columns, one fact per line below; an unknown value is a `?`
  whose reason is given once under the table;
- its Quest (project, worktree, git, pull request), the actions, and the **Journal**, which is the
  preview.

`I` opens the same sheet, compact, in a narrow sidebar (the full portrait from 80 columns), with every
fact below it. From 80 columns every agent row in the list carries its health bar and gold.

`[theme.harnesses.cc]`, `.oc` and `.om` set the `class` and `avatar` for Claude Code, opencode and omp.

## Motion

In the immersive presentation (never in plain) agentlemancer also moves, always under `[list] animation`
and never on a guess:

- **Row effect.** A real outcome (a Summon or Resurrect that arrived cleanly, a delivered Slay, a saved
  Bury, a Card that entered Needs you or Done) brightens that Card's own rows for under a second.
- **Title screen.** Until the first observation is accepted, the necromancer and the name's block
  letters, lit one per frame, are drawn with `Waiting for the first observation`. Until then only `q`,
  `?`, `esc` and navigation act; every other key says `Still reading Sessions`.
- **Footer.** Keys are drawn as keycaps; the notice, progress, armed guidance and flash are stacked in
  that order. From 92 columns the footer shows a tip (`space`, `enter`, `I`), chosen by what the key
  will do right now so it never promises what the key will not do.
- **Mascot.** A friendly necromancer in the list's empty bottom-left corner rests until a minute passes
  without a key or button (mouse motion does not count), then at most every two minutes makes a
  six-second bout. It says only what is true of the agents the sidebar shows, and takes it back when it stops
  being true.

Every motion is cancelled by an overlay, a resize, a lost focus or a row that is no longer drawn, and
none is replayed. With nothing visible changing, no frame is drawn at all.

`[list] animation = "off"` stops the NEEDS YOU shimmer, the entry sweep and the turning Busy glyph, and
in the immersive presentation also the row effect, the title-letter lighting, the mascot's bouts, the tip
rotation and the refusal shake.

## Themes, tiers and colour

- `[theme] name`: `"cold_crypt"`, `"votive"` or `"seance"`.
- `[theme] tier`: `"unicode"`, `"nerdfont"` or `"ascii"`.
- `[theme] per_state = false` draws one dot for every state instead of distinct shapes.
- `NO_COLOR` and the ASCII tier keep the meaning and draw only what changes by shape. Under `NO_COLOR` no
  cell of any frame carries a colour, so bold, dim and reverse (the only styling left) reach the
  terminal intact.

## The Portal animation

`[portal] animation = true` plays a 1.5-second purple ellipse *in the pane you designate as the Portal*
(with `gentle portal`, a WezTerm keybinding, or the `p` picker), so the confirmation appears where you are
already looking. It writes only to the pane's display, never to the running application's input, and it
can neither delay nor fail the designation. It ends by blanking the small box it drew rather than
restoring what was underneath (a terminal cannot be asked what was there without putting bytes in the
running application's input): over a full-screen app the app's next repaint erases it; over a shell
prompt, `Ctrl-L` does. That leftover is why it is off by default.

## Platforms

Everything here is tested on Linux. **macOS is unverified** for the motion and the ledger-driven vitals:
the macOS code paths are unchanged, but not tested on a real Mac.
