# Projects and worktrees

agentlemancer shows your agents by project and by git worktree, observed from git and never derived
from the agents. It can create, remove, sweep and prune worktrees, from the list or from the command
line.

Decisions: [ADR-0031](adr/0031-projects-and-worktrees-observed-from-git.md) (projects and worktrees),
[ADR-0035](adr/0035-one-row-grammar-and-the-worktree-cells.md) (the row and its cells),
[ADR-0042](adr/0042-worktree-add-and-summon-from-the-cli.md) (`gentle worktree add`, `gentle summon`),
[ADR-0043](adr/0043-remove-a-worktree-and-its-merged-branch.md) (removal),
[ADR-0044](adr/0044-the-cockpit-creates-a-worktree-and-summon-lands-with-it.md) (creation from the list),
[ADR-0045](adr/0045-sweep-and-the-spells-input.md) (sweep),
[ADR-0055](adr/0055-delete-a-worktree-with-uncommitted-work.md) (forced deletion),
[ADR-0056](adr/0056-prune-stale-worktree-registrations.md) (prune).

## Projects

A project is a git repository, a plain folder, `~` or `(no folder)`, drawn as one collapsible section.
A project appears when an agent's folder resolves to it.

- `gentle project add <path>` keeps a project in the list with no Session in it.
- `gentle project hide <path>`, or `h` on its header, draws it only while a living agent is in it (a
  Dead one keeps no project on the list).
- `gentle project unhide <path>`, or `ctrl+u` on its row in the Finder, brings it back.
- `[worktrees] hide` globs in `config.toml` hide individual worktrees the same way.

The path resolves to its repository's root (a linked worktree to its main checkout), else to the
folder itself. Each command is idempotent. A file manager can add the folder you are in with one key;
in yazi, for example, a `keymap.toml` entry
`{ on = ["g", "a"], run = "shell 'gentle project add .'", desc = "add this folder to agentlemancer" }`.

## Worktree rows

Every git worktree of a repository project is a row, whether or not a Session is in it: `⌂ main`
first, then `ψ <name>`, newest first. Every agent in the worktree sits under it, whatever its state.

A worktree row has three **cells**, for development, review and merge. Their fill is how far the branch
has come; their colour says whether it is fine, pending, failing or unknown. A `✎` marks uncommitted
changes. From 80 columns the row also shows ahead/behind and lines changed (`+x −y`); a branch whose
changes have landed on the base, or whose pull request merged at this commit, reads `merged` there
instead.

- `i` shows the worktree's git facts, and its pull request and checks (see
  [Pull requests and checks](presentation.md#pull-requests-and-checks)).
- `enter` goes there: a new tab when no pane is in it, that pane when one is, a picker when several are.
  The third click on its row does the same (the first selects it, the second arms it).
- `s` on a worktree row starts an agent there (see [Summon](#summon-lands-with-the-worktree)).
- A worktree **folds** like a project (`space`, or a click on its arrow): its agent rows go, and its row
  shows every agent's glyph. It stays folded across restarts: `state.json` keeps the folded worktrees'
  paths. A path that names no worktree today is kept, so a worktree recreated there comes back
  folded.

## Creating a worktree

### From the command line

`gentle worktree add <name>`, run in a repository's main checkout or any of its worktrees, creates a
worktree for that branch:

1. an existing local branch is checked out;
2. else a remote-tracking `<remote>/<name>` from the last fetch (of any configured remote) becomes a
   local branch tracking it;
3. else a new branch starts at the project's base.

It says which. Nothing is fetched. `--new` refuses a branch that exists; `--from <ref>` starts the new
branch at `<ref>`. The folder comes from `[worktrees] path` (default `{parent}/{repo}-{slug}`). git runs
with your hooks, so a repository's `post-checkout` hook sets the new worktree up; a failing hook is
shown with what it wrote, and the command exits 1. stdout is the new worktree's path alone, so
`cd "$(gentle worktree add fix/1234)"` works.

### From the list

`n` on any row of a repository project opens a one-line field naming the project. `enter` creates the
worktree exactly as `gentle worktree add <name>` does (the same three cases, the same refusals, the same
`[worktrees] path`, your hooks, nothing fetched; never `--new` or `--from`). git runs on its own thread,
so a slow hook blocks neither the list nor your keys. A refusal keeps the field open with its reason. A
clean creation closes it and opens the Summon picker for the new worktree; `esc` there leaves just the
worktree. Quitting while a hook runs does not stop git or break the hook's output.

### Summon lands with the worktree

`gentle summon <claude|opencode|omp> <folder> [--tab]` starts that Harness's agent in the folder,
landing with its worktree: beside the pane already there (the one you ran it in, when it is one of
several), else in a new tab titled `ψ <short name>`. `--tab` always opens a new tab. The new pane is
brought to the front: in another window by asking the installed WezTerm bridge to raise it, and saying
so when it cannot. It runs only inside WezTerm and types nothing into any pane.

`s` on a worktree row lands by the same rule: a new tab when no place is there, a split beside the one
place, a picker for several. It never lands beside a pane in the Shadowrealm. A place in another window
is raised through the bridge; the message says "asked" until two fresh `wezterm cli list-clients`
readings show the pane focused by its client, or a 4-second deadline passes. It never says "raised".

## Removing a worktree

`d` on a worktree row, or `gentle worktree remove <path>`, removes a linked worktree with
`git worktree remove`. agentlemancer's checks come first; a removal is refused:

- for the main checkout;
- with a living agent in it (a Buried one included: Slay it first);
- for a detached `HEAD` carrying commits nothing else holds;
- while this agentlemancer is still creating a worktree (a hook may be setting up a folder; the check
  lifts when the creation finishes).

The removal is plain first, so git's own refusal of a dirty worktree stands and is shown; only `d`'s
second dialog (below) can then force it. `d` asks first, defaulting to No, and names the panes that stay
open: agentlemancer closes no pane and kills no process. The Dead agents in the worktree are Buried with
it and stay in the Finder.

**The branch.** Its local branch is deleted too only when **proven merged**: the branch has commits of
its own and they have landed on the project's base, or its pull request was merged at the branch's own
tip. In `d`'s dialog this is a pre-checked `[x] also delete branch <b> (merged: <evidence>)` that `space`
unchecks; on the command line it is `--delete-branch`, which refuses before any write when the branch is
not proven merged. Only the local branch is deleted, never a remote one; nothing is fetched or pushed.

A removal has no undo, and after one `u` undoes nothing older.

### Forcing a deletion

When git refuses a plain removal from `d` because the worktree holds uncommitted work (modified, staged
or untracked files, or a populated submodule), and the worktree is unlocked and what it holds could be
read, a second dialog offers to force it. It lists exactly what goes: the counts, the first eight paths,
each populated submodule's private repository and the commits only it holds, and the first dialog's
branch, open-pane and Dead-agent lines. It asks you to type the worktree's exact folder name. `y` is just
a letter there; `esc` closes and writes nothing; a wrong or empty name says `type "<name>" to delete it`.

When you submit, every check and git's status are read again: a path that appeared or disappeared since
the dialog opened refuses the deletion. (A content edit that keeps the same status line is not noticed
and is deleted.) Only then does `git worktree remove --force` run, once. A git that was ended by a signal
gave no refusal, so nothing is offered. The full explanation of a changed check stays under `!` beside
git's own refusal.

Nothing else ever forces a removal: not the sweep, not the command line, and not the offer to remove a
worktree that a Bury left empty ([ADR-0020](adr/0020-archive-the-first-git-write.md)).

## Sweeping a project

`R` on a repository project's header (folded or open; a folded one is opened for the sweep and folds
again after) puts its worktree rows into sweep mode in the list itself. Each candidate gets a box:

- `[x]` only on proof: the branch's changes have landed on the base, or its pull request was merged at
  its own tip;
- `[ ]` for a pull request closed without merging, an upstream that is gone (as of the last fetch), and
  every other worktree removal would allow;
- `[?]` while its facts are being read;
- no box, with the reason on the selected row's second line, for the main checkout, a worktree with a
  living agent, a dirty worktree and any other worktree removal would refuse.

`space` or a click toggles a box; `enter` asks one Yes/No naming how many worktrees and which branches
go; `esc` leaves with nothing written. On Yes each checked row is removed exactly as `d` removes it, one
at a time in the background, each decided again on facts read at its turn. A refusal or failure on one
row is reported and the others still go; its Dead agents are Buried with it; open panes stay open;
nothing can be undone with `u`. While a sweep runs, `d`, a second `R` and `n` are refused. The last
sweep's report, every row clean or not, is under `!`. Nothing is fetched. There is no command-line sweep.

## Pruning registrations

`P` on a repository project's header previews every stale worktree registration of that repository (git
lists it as `prunable` and its folder is known to be gone) and asks
`Prune stale worktree registrations in "<project>"?`. `[No]` is marked when the dialog opens;
`tab`/`left`/`right` move the mark, `enter` answers it, `y` is Yes, `esc` cancels.

On Yes the set is read again and git is asked what it would prune. If either differs from the preview,
nothing is written; otherwise `git worktree prune --expire now --verbose` runs, and the footer counts
`Pruned <n> registrations` from a listing read back afterwards. `!` keeps every registration's result.
No folder, branch, Card or byte of `state.json` is touched. A locked registration is never a candidate,
and a `prunable` entry whose folder is there (or could not be read) refuses the whole prune.
