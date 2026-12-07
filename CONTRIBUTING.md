# Contributing to agentlemancer

Thank you for looking. agentlemancer watches other programs' sessions and must never harm them or
misreport them, so changes go through a few more gates than usual. `README.md` says what a user sees;
`AGENTS.md` adds what a coding agent working in this repository needs.

## How to contribute today

- **Issues are open.** Report a bug (name your versions: agentlemancer, WezTerm, the agents) or
  suggest a change with the issue templates. Security problems go through
  [SECURITY.md](SECURITY.md), never an issue.
- **Pull requests are open to collaborators only.** The project does not take outside pull requests
  at the moment. If you have a fix, describe it in an issue, with the patch inline if it is short.
- **Forks are welcome** under the [licence](LICENSE).

The rest of this page is how changes are made here, for collaborators and for anyone working in a
fork.

## Before you start

- **Small fixes** (a typo, a wrong doc, an obvious bug with a test, a fact added only to the `i`/`I`
  overlay): straight to a pull request.
- **Anything larger** — a new key, a new state, a fact in the detail pane, a config field, a file
  format, a new dependency — starts with an issue. Decisions are recorded as ADRs in `docs/adr/`
  (indexed in [docs/adr/README.md](docs/adr/README.md)), and a change that contradicts one starts
  with an amendment to it.
- Read `CONTEXT.md` before naming anything. Identifiers use its vocabulary verbatim.

## Decisions, code and documents

ADRs record decisions; the code implements them; descriptive documents (`README.md`, `docs/*`,
`CONTEXT.md`, `docs/ARCHITECTURE.md`) describe the code. If the code contradicts an accepted ADR, the
code has a bug. If a descriptive document contradicts the code, fix the document.

A maintainer decides, in the pull request. Where the rules ask for "human approval", they mean a
maintainer's approval in the pull request. An ADR or an amendment is proposed in a pull request and
accepted when a maintainer approves it; its **Authority** line names the issue or pull request.
[docs/adr/README.md](docs/adr/README.md#proposing-a-record-or-an-amendment) has the steps and
[docs/adr/TEMPLATE.md](docs/adr/TEMPLATE.md) the shape.

## Setting up

Prerequisites for the fast suite:

- Rust through [rustup](https://rustup.rs), which installs the toolchain pinned in
  `rust-toolchain.toml`, and a C toolchain.
- The system SQLite library, which the build links against (`libsqlite3-dev` on Debian and Ubuntu,
  `sqlite` on Arch, `sqlite-devel` on Fedora).
- git newer than 2.39.5: 2.39.5 cannot `git worktree add -b` on a repository with no commits, which
  the repository-probe tests do.
- `/bin/zsh`, and `ps`.
- Node.js (`node` on `PATH`): the opencode plugin and omp extension tests run the generated code under
  it, and fail without it.
- python3, for the git hooks below (the identity census).
- cargo-deny 0.20.2, the version CI pins, for the battery's dependency check:
  `cargo install cargo-deny --version 0.20.2 --locked`.

```sh
git clone https://github.com/andreluecke/agentlemancer.git
cd agentlemancer
git config core.hooksPath scripts/hooks   # the identity census on every commit
cargo build --workspace                   # the toolchain is pinned in rust-toolchain.toml
scripts/battery-test.sh                   # test, clippy, fmt, rustdoc and cargo deny
```

### The commit hooks

The hooks run `scripts/identity_census.py`, which refuses machine and personal identity in what the
repository publishes: `pre-commit` checks the staged files, `commit-msg` the commit message. Its
classes are `private-ipv4` (a LAN, VPN or carrier-NAT address), `personal-mail` (an address at a
personal mail provider such as gmail, outlook, icloud, gmx or proton) and the maintainer's private
denylist, which only CI has. So a `Signed-off-by:` or `Co-authored-by:` line with a personal address
is refused. Neither line is required: there is no DCO sign-off. If you add one, use your GitHub
`noreply` address.

`.arc/` is reserved for the maintainer's tooling: never commit it. CI fails when it is tracked, and
the pre-commit hook refuses it on `main`.

## Running the tests

`scripts/battery-test.sh` runs the fast suite (test, clippy, fmt, rustdoc, `cargo deny check`),
prints one summary line when everything is green and only what failed otherwise. The fast suite
never touches your real agent configs, data or running WezTerm; CI runs it on Ubuntu.

`cargo deny` is CI's dependency gate (`deny.toml`): advisories, licences, bans and sources. It
downloads the RustSec advisory database on every run, so the battery needs the network, and it can
turn red without a change of yours when a new advisory names a crate in `Cargo.lock`. That is the
point: it fails before a push rather than after. Update the crate (`cargo update -p <crate>`) in its
own commit. CI also runs every Monday, so an advisory against an unchanged `main` shows up within a
week.

The end-to-end journeys drive a real agentlemancer inside a private, headless WezTerm and are not run
in CI. `scripts/e2e-local.sh` runs them in a Linux Docker image, in both presentations; that is the
usual way. A native run needs a nightly `wezterm` and `wezterm-mux-server`
([docs/wezterm.md](docs/wezterm.md#what-agentlemancer-needs-from-wezterm)) and `/bin/zsh`, and must
stay serial:

```sh
cargo build --workspace
AGENTLEMANCER_E2E_REQUIRE=1 cargo test -p agentlemancer-e2e -- --ignored --test-threads=1
```

Without `AGENTLEMANCER_E2E_REQUIRE=1` a journey that cannot find WezTerm or `/bin/zsh` prints a skip
line and **passes**, so a run on a machine without them is green and has tested nothing. With it set,
the missing program fails the run. The Docker image sets it. `docker/README.md` lists what else each
test file needs.

## How to see a UI change

`gentle-qa` (`docs/QA.md`) starts your build of agentlemancer in a private, headless WezTerm with
stub agents, takes keys and clicks, and prints the screen as text. It never touches your real
WezTerm or agent data. It needs the same programs as the journeys: a nightly `wezterm` and
`wezterm-mux-server` pair, found through `AGENTLEMANCER_E2E_WEZTERM_DIR`, then `PATH`, then
`/Applications/WezTerm.app` on macOS, and `/bin/zsh`. Without the pair, `gentle-qa up` stops and
names where it looked.

```sh
cargo build --workspace
S=$(./target/debug/gentle-qa up --agents 2 --dead 1 | head -1 | cut -d' ' -f2)
./target/debug/gentle-qa keys   --session $S j enter
./target/debug/gentle-qa screen --session $S
./target/debug/gentle-qa down   --session $S
```

`up --cols N --rows N` starts every pane at that size, so `--cols 130 --rows 40` shows the detail
pane; `--theme-line 'mode = "plain"'` shows the plain presentation. Without WezTerm on your machine,
run the same commands in the e2e image, which carries a nightly WezTerm and has already built the
workspace:

```sh
docker build -f docker/e2e.Dockerfile -t agentlemancer-e2e .
docker run --rm -it agentlemancer-e2e bash
```

## Change recipes

### Add a key

No ADR owns the key map as a whole. Amend the ADR of the feature the key belongs to (ADR-0043 for
`d`, ADR-0045 for `R`, ADR-0056 for `P`); a digit key is ADR-0058's, and a change to the three
gestures (go to it, bring it here, send it away) amends ADR-0005. A key lives in these places:

1. **The handler**, in `crates/agentlemancer-ui/src/input.rs`. `handle_key_in` sends a key to the
   handler of whatever is open: `handle_list` for the list with no overlay, `handle_finder`,
   `handle_summon`, `handle_info` and the other `handle_*` functions for each overlay. The handler
   only emits an `Intent` (which `agentlemancer_core::plan` decides) or a `KeyOutcome`; it never
   decides anything. A click that does the same thing goes in `handle_mouse`.
2. **`KEY_HELP` and `KEY_HELP_PLAIN`**, in the same file: one entry in each, at the same position,
   with the same `keys` and `section`; only `effect` differs (the immersive and the plain words).
   The `?` overlay draws them. A key that works only inside an overlay is listed in the overlay
   table of `input.rs`'s module doc, and in these tables too when `?` should teach it, as the
   Finder's `ctrl+u` and `ctrl+o` are.
3. **The tests that hold the tables to the handler**: `crates/agentlemancer-ui/tests/keys.rs`
   (`every_key_the_help_lists_is_really_bound`, `every_bound_single_char_key_is_in_key_help`) and
   `crates/agentlemancer-ui/tests/lexicon.rs` (`the_plain_key_map_has_the_same_shape_as_the_necromancer_one`).
   They fail until steps 1 and 2 agree. Add a test of what the key does beside the other key tests
   in `crates/agentlemancer-ui/tests/`.
4. **README.md's [key table](README.md#keys)**. No test checks it.
5. **CONTEXT.md**, if the key introduces a term: a `**Term**:` entry with its `_Plain_` and `_Avoid_`
   lines. `cargo test -p agentlemancer-core --lib lexicon` checks every entry against the lexicon in
   `crates/agentlemancer-core/src/lexicon.rs`.
6. **The acceptance feature** in `docs/acceptance/` that describes the feature, the amended ADR, and
   a `CHANGELOG.md` entry naming it.

### Add a fact to the detail pane

The curated detail pane is decided in ADR-0035 ("The detail pane"), the immersive character sheet in
ADR-0052: a new fact there amends one of them. A fact that needs a new read is also a new boundary:
add it to [docs/blast-radius.md](docs/blast-radius.md). The places, all under
`crates/agentlemancer-ui/src/render/`:

1. **`detail_lines`** in `cockpit.rs`: every fact of a subject, one `label: value` line each. The
   `i`/`I` overlay and the full-screen Finder draw it. Every fact is here first, so the overlay never
   loses one (ADR-0033). An agent's lines come from `card_info_lines`.
2. **`pane_lines`** in `cockpit.rs`: the curated facts form, from 125 columns. It calls
   `worktree_pane`, `agent_pane` or `project_pane`. The short form (105 to 124 columns) is
   `short_facts`.
3. **`immersive.rs`**: in the immersive presentation an agent's detail is the character sheet,
   `full_sheet` and `compact_sheet`. The ledger's Stats come from `sheet_stats` in `ledger.rs`.
4. **CONTEXT.md's "Detail" entry**, which lists the curated facts.

A value from another program goes through the inert boundary at the point it is interpolated
(ADR-0026). The tests are in `crates/agentlemancer-ui/tests/cockpit.rs` and `immersive_sheet.rs`.

### Where to start in the large files

- **`crates/agentlemancer-ui/src/input.rs`**: `handle_key` is the entry point for a key and
  `handle_mouse` for a click; `handle_key_in` dispatches to one `handle_*` function per overlay, and
  `handle_list` holds the list's keys. `KEY_HELP` and `KEY_HELP_PLAIN` are the key map.
- **`crates/agentlemancer-core/src/reconcile.rs`**: `reconcile` is the one entry point: it folds one
  tick's observations and hook events into Card states and projects. The module doc states the rules
  it applies, one heading each (Rule L, Rule S, and so on; [docs/labels.md](docs/labels.md#2-rule-index)
  indexes them); each rule's functions follow in the file. The second half of the file is its tests.
- **`crates/agentlemancer-ui/src/render/cockpit.rs`**: `frame_layout` cuts one frame into the list,
  the detail pane and the footer; `draw_detail` draws the pane; `detail_lines` and `pane_lines` are
  its facts and `detail_actions` its action labels.

## Labels in comments

Many code comments and ADRs cite labels such as *Arc N*, *slice N*, *ruling Rn*, *F-n*, *A-Qn* or
*the operator*. They come from the maintainer's private process records, which are not published;
you are not expected to find them. [docs/labels.md](docs/labels.md) explains the ones that remain,
and the ADR cited beside a label is its public source. New code and docs cite ADRs, issues or pull
requests, never a private label.

## Pull request checklist

The same list is in `.github/pull_request_template.md`.

- `scripts/battery-test.sh` is green: tests, zero clippy warnings, `cargo fmt`, rustdoc, `cargo deny`.
- New behaviour has tests through the public interface, isolated in their own temp dirs, waiting on
  state rather than sleeping. No test is skipped, disabled or weakened to make a change pass.
- The rules in `AGENTS.md` and `docs/PRINCIPLES.md` hold, above all: never lie about state, no panics
  or `unwrap` on input, and another program's bytes reach the terminal only through the inert
  boundary ([ADR-0026](docs/adr/0026-inert-terminal-boundaries.md)).
- Documents the change makes false are updated in the same pull request: `README.md`, the user guides
  in `docs/*.md`, `CONTEXT.md`, `docs/ARCHITECTURE.md`, `docs/blast-radius.md`, the ADR it amends.
- `CHANGELOG.md` has an entry when the change alters a key, a configuration field or an on-disk
  format, naming its ADR.
- No machine or personal details (host names, home paths, private addresses) in code, fixtures,
  docs or commit messages. The census hook and CI check for them.
- A new dependency is a reviewed decision: say why in the pull request.

## Licensing

agentlemancer is licensed under Apache-2.0. By contributing you agree that your contribution is
licensed under the same terms (section 5 of the license). Code copied from elsewhere must be
compatible and keep its attribution in `NOTICE`; GPL code (for example cmux) may be read for ideas
but never copied.
