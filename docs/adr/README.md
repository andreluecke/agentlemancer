# Architecture decision records

Each record states one decision and why it was taken. Records are not rewritten: a later change is a dated
amendment in the same file, or a new record that supersedes the old one, and each file's **Status** line lists its
amendments. A change that contradicts a record starts with an amendment to it. ADRs record decisions; the code
implements them; descriptive documents (`README.md`, `docs/*`, `CONTEXT.md`, `docs/ARCHITECTURE.md`) describe the
code. If the code contradicts an accepted ADR, the code has a bug. If a descriptive document contradicts the code,
fix the document.

## Proposing a record or an amendment

Anyone may propose one, in a pull request. Open an issue first for anything larger than a fix
([CONTRIBUTING.md](../../CONTRIBUTING.md#before-you-start)).

- **A new record**: copy [TEMPLATE.md](TEMPLATE.md) to `NNNN-short-title.md` with the next free number, set
  **Status** to `Proposed`, and add its row to the table below.
- **An amendment**: append a section `## Amendment YYYY-MM-DD — <what changes>` to the record. It says what it
  replaces and why, and carries its own **Authority** line. Add its date to the record's **Status** line and to
  its row below.
- **Authority** names the public issue or pull request where the decision was made (`#123`). Older records name
  rulings from the maintainer's private process records instead; [docs/labels.md](../labels.md) explains those
  labels.

A maintainer accepts a record or an amendment by approving its pull request; a new record's **Status** then reads
`Accepted`. "Human approval", wherever the rules ask for it, means a maintainer's approval in the pull request.
The code that implements a decision may land in the same pull request or a later one.

## Index

Titles keep the names of their day (`D`, `gent`); the summaries use today's (`d`, `gentle`).

| ADR | Title | Status | Summary |
|---|---|---|---|
| [0001](0001-external-observer-not-terminal-host.md) | agentlemancer observes WezTerm from outside; it never hosts terminals | Accepted | agentlemancer is a standalone TUI that watches WezTerm through `wezterm cli` and the agents' own files; it never owns a terminal. |
| [0002](0002-hooks-on-disk-state-detection.md) | Agent state via permanently installed passive hooks that append to disk | Accepted; amended (latest 2026-11-12) | Agent state comes from hooks installed once into each harness, which append events to files agentlemancer reads; too few signals read `Unknown`. |
| [0003](0003-three-port-architecture-pure-reconcile-core.md) | Three ports, a pure reconcile core, and effects as data | Accepted; amended (latest 2026-12-03) | Ports and adapters around a pure core: `reconcile` derives state, `plan` decides actions as data, `execute` reports one outcome per command. |
| [0004](0004-arrivals-placement-call-as-move-banish-as-sigterm.md) | Arrivals: placement, Call as a pane move, Banish as SIGTERM only | Accepted; amended (latest 2026-08-08) | Every arrival carries a placement chosen by the key; Call moves a living pane; ending an agent (then Banish, now Slay) is one SIGTERM to one attributed pid. |
| [0005](0005-focus-slot-shadowrealm-and-refusal-hints.md) | The focus slot, the Shadowrealm, and refusals that teach once | Accepted; amended (latest 2026-11-15) | The Portal (first called the focus slot), the Shadowrealm for panes kept alive out of sight, `enter` as Jump in the sidebar, and refusals that explain themselves once. |
| [0006](0006-heartbeat-hooks-event-file-rotation-and-claim-standing.md) | Heartbeat hooks, event-file rotation, and claim standing | Accepted; amended (latest 2026-11-08) | Heartbeat and waiting hooks for Claude Code, event-file rotation, and corroborating evidence that may support a state but never contradict a hook. |
| [0007](0007-arrival-integrity-spawn-receipts-auto-designation.md) | Arrival integrity: spawn receipts, auto-designation, and pane names a human recognizes | Accepted | Spawn receipts stop a second resume of one Session, an arrival with no Portal becomes the Portal, and panes are named the way a person sees them. |
| [0008](0008-first-start-adopts-the-world.md) | First start adopts the world: Raise what is alive, Bury the rest, and never auto-Raise a ghost | Accepted; amended (latest 2026-08-11) | On first start, Raise every Session with a live process and Bury the rest of the Catalog; never auto-Raise a Session with no Catalog row. |
| [0009](0009-adopting-the-shadowrealm-never-starting-a-server.md) | Adopting the Shadowrealm by its own marker, and never starting a mux server | Accepted; amended (latest 2026-08-10) | The Shadowrealm is found by its own marker (later a WezTerm workspace), and no `wezterm cli` call may start a mux server. |
| [0010](0010-login-shell-spawn-resolution.md) | Every agent spawn runs through the user's login shell | Accepted; amended (latest 2026-11-12) | Every agent spawn runs through the user's login shell (`/bin/zsh -l -i -c "exec …"`); `[programs]` may name an absolute path per harness. |
| [0011](0011-the-tui-plugin-door.md) | The TUI plugin door: agentlemancer installs a second opencode plugin, and the install stays automatic | Accepted; amended (latest 2026-10-12) | A second, generated opencode plugin in the TUI reports the Session it shows, installed automatically like the server plugin. |
| [0012](0012-the-lineage.md) | One Card per lineage head, proven by record-uuid overlap | Accepted; amended (latest 2026-10-18) | One Card per lineage head: a Claude Code Session's Dead ancestors, proven by shared record uuids, fold behind it. |
| [0013](0013-screen-corroboration-of-waiting.md) | Screen corroboration of Waiting | Accepted; amended (latest 2026-10-12) | A pane's visible text may lift `Unknown` to `Waiting` when it matches a measured permission-dialog signature, and do nothing else. |
| [0014](0014-the-design-system-loader.md) | The design system loader | Accepted; amended (latest 2026-10-30) | The design system: themes as data, a closed set of colour roles, three glyph tiers, a contrast check at load, and focus reporting. |
| [0015](0015-the-lexicon.md) | The lexicon | Accepted; amended (latest 2026-10-29); the theme mode chooses the words since [ADR-0051](0051-presentation-theme-mode.md) | Every user-facing word comes from one two-column table: the necromancer words or plain ones. |
| [0016](0016-the-query-surface.md) | The query surface | Accepted | The Finder becomes a query surface with facets, negation and ranking, and fills missing facts with a budgeted probe of the visible rows. |
| [0017](0017-spell-targeting-the-destination-flow.md) | Spell-targeting: the destination flow | Accepted | Arm a Session in the Finder, then pick a destination pane; the arrival takes that pane's place under strict eligibility rules. |
| [0018](0018-ghost-completion.md) | Ghost completion | Accepted | The Finder's query line shows a ghost completion and a hint naming what a facet key accepts. |
| [0019](0019-chambers.md) | Chambers: worktree grouping, observe-only | Accepted; amended (latest 2026-10-18); A1–A3, A5 and A6 superseded by [ADR-0031](0031-projects-and-worktrees-observed-from-git.md) | A git worktree is drawn as a chamber: its Cards grouped under a header row, observed and never written. |
| [0020](0020-archive-the-first-git-write.md) | Archive: the first git write | Accepted; amended (latest 2026-11-16) | Bury becomes undoable without a confirmation, and a Bury that empties a worktree offers to remove it: agentlemancer's first git write. |
| [0021](0021-the-e2e-git-fixture.md) | The e2e git fixture, and J12/J13 | Accepted | An end-to-end test fixture that creates real git worktrees, and the journeys that exercise worktree removal. |
| [0022](0022-honest-folders-honest-titles.md) | Honest folders, honest titles | Accepted | A Raised Card learns that its folder is gone, and every title is scrubbed where it enters. |
| [0023](0023-spells-the-spell-runs.md) | Spells, the Spell runs | Accepted; amended (latest 2026-11-13) | Spells: the user's own executables in the spells folder, listed in the Spellbook and run by agentlemancer. |
| [0024](0024-the-snappy-tick.md) | The snappy tick | Accepted; amended (latest 2026-12-03) | Tick subprocess work moves off the UI thread to one gather worker, with probe cadences, staleness rules and a tick trace. |
| [0025](0025-the-lua-bridge.md) | The Lua bridge | Accepted; amended (latest 2026-12-03) | An opt-in WezTerm Lua module: it once reported focus gestures (retired), and now raises a pane's window on a Jump when a request carries the install's token. |
| [0026](0026-inert-terminal-boundaries.md) | Inert terminal boundaries | Accepted | Control and bidi characters from other programs are shown as visible, inert placeholders. |
| [0027](0027-publication-readiness.md) | Publication readiness | Accepted; amended (latest 2026-12-02) | The licence (Apache-2.0), the author identity, and the checks a published tree passes. |
| [0028](0028-omp-harness-and-pane-title.md) | The omp harness and the pane-title input channel | Accepted; amended (latest 2026-11-16) | omp becomes a third harness, and a pane's title becomes an input channel for state. |
| [0029](0029-done-and-seen.md) | Done, and the attention that clears it | Accepted; attendance amended by [ADR-0041](0041-unread-and-the-shimmer.md) | `Done` marks a finished turn nobody has looked at yet, until attention clears it. |
| [0030](0030-the-rule-engine-as-an-input-channel.md) | The rule engine as an input channel | Accepted | Pane text and titles are judged by a rule engine whose verdicts change state only through named, gated transforms. |
| [0031](0031-projects-and-worktrees-observed-from-git.md) | Projects and worktrees, observed from git | Accepted; amended (latest 2026-10-21) | Projects and worktrees come from git itself, so every worktree has a row whether or not an agent works in it. |
| [0032](0032-read-only-git-facts.md) | Read-only git facts, and the lanes that learn them | Accepted; amended (latest 2026-11-08) | A worktree row's git facts (ahead/behind, merged, dirty, lines changed) come from read-only git calls on their own lanes. |
| [0033](0033-the-cockpit.md) | The cockpit — zoom, the width cut, the detail pane and the full-screen Finder | Accepted; amended (latest 2026-10-30) | The cockpit: zoom, a second layout from 80 columns, a detail pane, and a full-screen Finder. |
| [0034](0034-pane-preview-and-pr-facts.md) | The pane preview, and PR and checks over `gh` | Accepted; amended (latest 2026-10-30), including by [ADR-0048](0048-github-enterprise-hosts.md) | A live preview of the selected agent's pane, and pull request and check facts read through `gh`. |
| [0035](0035-one-row-grammar-and-the-worktree-cells.md) | One row grammar at every width, and the worktree cells | Accepted; amended (latest 2026-10-30) | One row grammar at every width, and three cells on each worktree row. |
| [0036](0036-bridge-v2-raises-another-window-on-jump.md) | Bridge v2 — a Jump asks WezTerm to raise another window | Accepted; amended (latest 2026-12-03) | Bridge v2: a Jump to a pane in another window asks the WezTerm GUI to raise that window. |
| [0037](0037-layout-flow.md) | Layout flow — one anchoring rule, a revealed pane, copies, and one fold | Accepted; amended (latest 2026-10-30) | One anchoring rule across widths, a revealed detail pane, copies in the attention sections, and one fold for projects, worktrees and Lineages. |
| [0038](0038-bridge-v3-raises-a-window-on-niri.md) | Bridge v3 — a Jump raises another window on niri through a title marker | Accepted; amended (latest 2026-11-13) | Bridge v3: on niri, a Jump raises another window through a title marker and `niri msg`. |
| [0039](0039-what-supersedes-a-claim-and-an-omp-spawn-runs-order.md) | What supersedes a claim, and the order of an omp spawn run | Accepted; amended (latest 2026-10-20) | Only an event of an unknown kind supersedes a claim, and within one spawn run the reporter's pid orders the events. |
| [0040](0040-claude-codes-own-records-end-a-refused-waiting.md) | Claude Code's own records end a refused Waiting | Accepted; amended (latest 2026-11-12) | Claude Code's transcript and status file together may end a Waiting that a refused permission dialog leaves behind. |
| [0041](0041-unread-and-the-shimmer.md) | Unread, read by a click — and the Needs you shimmer | Accepted; amended (latest 2026-10-31) | An agent stays unread until a click or `enter` reads it, and the Needs you header shimmers. |
| [0042](0042-worktree-add-and-summon-from-the-cli.md) | `gent worktree add` and `gent summon` — creating a worktree and landing an agent from the CLI | Accepted | `agentlemancer worktree add` and `agentlemancer summon` create a worktree and start an agent from the command line. |
| [0043](0043-remove-a-worktree-and-its-merged-branch.md) | Removing a worktree on request — `D`, `gent worktree remove`, and its branch when proven merged | Accepted; amended (latest 2026-11-16) | Remove a worktree on request (today `d` and `gentle worktree remove`), and delete its local branch only when it is proven merged. |
| [0044](0044-the-cockpit-creates-a-worktree-and-summon-lands-with-it.md) | The cockpit creates a worktree (`n`), and Summon lands with the worktree (`s`) | Accepted; amended (latest 2026-11-12) | `n` in the cockpit creates a worktree, and `s` on a worktree row starts the agent with that worktree. |
| [0045](0045-sweep-and-the-spells-input.md) | Sweep (`R`) in the list, and the Spell's input (`# agentlemancer: input`, `$AGENTLEMANCER_INPUT`) | Accepted; amended (latest 2026-11-12) | Sweep (`R`) removes several merged worktrees at once, and a Spell may ask for one line of input. |
| [0046](0046-clankomancer.md) | The name is `clankomancer`, the short binary `clank`, and every door agmancer opened stays open | Superseded by [ADR-0047](0047-agentlemancer.md) | The rename to `clankomancer`, replaced by ADR-0047. |
| [0047](0047-agentlemancer.md) | The name is `agentlemancer`, the short binary `gent` | Accepted; short binary superseded by [ADR-0060](0060-the-short-binary-is-gentle.md) | The name is `agentlemancer`; its short binary is now `gentle` (ADR-0060). |
| [0048](0048-github-enterprise-hosts.md) | GitHub Enterprise hosts for pull request facts | Accepted | Pull request facts also come from the GitHub Enterprise hosts listed in `[github] hosts`. |
| [0049](0049-session-ledger.md) | The session ledger — what a Session has spent and done, read from the Harness's own files | Accepted; amended (latest 2026-11-08) | The session ledger: turns, context left, cost and stats per Session, read from each harness's own files. |
| [0050](0050-ledger-io-model.md) | The ledger's I/O model — one dedicated lane thread, appended bytes, file events | Accepted; amended (latest 2026-11-13) | The ledger is read on one dedicated thread from appended bytes and file events, within fixed CPU limits. |
| [0051](0051-presentation-theme-mode.md) | Presentation — one theme mode chooses the look and the words | Accepted; amended (latest 2026-12-03) | One theme mode, `immersive` or `plain`, chooses both the look and the words. |
| [0052](0052-character-sheet-and-journal.md) | The character sheet A, the Journal, and the vitals on the rows | Accepted; amended (latest 2026-10-31) | The immersive character sheet, the Journal (the pane preview), and vitals on the rows. |
| [0053](0053-sheet-polish-reads-under-overlays-honest-gauge.md) | The sheet's polish, the reads an overlay keeps, and an honest gauge | Accepted | The sheet's polish, ledger reads that continue under overlays, and a gauge that rounds honestly. |
| [0054](0054-motion-title-footer-mascot-reading-progress.md) | Motion in immersive — effects, the title screen, the keycap footer, the mascot — and a first read's progress | Accepted; amended (latest 2026-11-13) | Motion in the immersive mode (effects, the title screen, the keycap footer, the mascot) and a first read's progress. |
| [0055](0055-delete-a-worktree-with-uncommitted-work.md) | Deleting a worktree with uncommitted work — `D`, after git refuses, behind a typed confirmation | Accepted; amended (latest 2026-11-06) | After git refuses to remove a worktree with uncommitted work, `d` may force the removal behind a typed confirmation. |
| [0056](0056-prune-stale-worktree-registrations.md) | Pruning stale worktree registrations — `P` on a repository's header, behind a preview | Accepted | `P` on a repository's header prunes stale worktree registrations after a preview. |
| [0057](0057-the-declarative-spell-file.md) | The Spell file — a declarative Spell's format, its check, the step environment and the result file | Accepted; amended (latest 2026-11-15) | The declarative Spell file: its TOML format, its check, the step environment and the result file. |
| [0058](0058-spell-keys-glyphs-and-the-dynamic-key-map.md) | Spell keys, Glyphs and the dynamic key map — the UI and gesture record of Spells | Accepted; amended (latest 2026-11-13) | Spells get digit keys and Glyphs, and the `?` help shows the key map as it is. |
| [0059](0059-process-facts-seam.md) | Two facts about a live process — its working folder and its start — on `OpenFileProbe` | Accepted | `OpenFileProbe` also answers a live process's working folder and start time. |
| [0060](0060-the-short-binary-is-gentle.md) | The short binary is `gentle` | Accepted | The short binary is `gentle`. |
