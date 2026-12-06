# agentlemancer — notes for coding agents

agentlemancer is a Rust TUI that runs in a WezTerm sidebar pane and tracks, revives and organizes
CLI coding-agent sessions (Claude Code, opencode, omp) and the git worktrees they work in. It is an
**external observer**: it never hosts terminals or owns PTYs (ADR-0001), and it learns everything by
polling `wezterm cli`, reading the agents' own files, and from hooks the user installs (ADR-0002).

This file holds what a coding agent needs on top of the documents a person reads. Read those first:

- `README.md` — what a user sees and does: the mental model, every key, configuration.
- `CONTRIBUTING.md` — prerequisites, the hooks, how to run the e2e suite and `gentle-qa`, the change
  recipes (a new key, a detail-pane fact), where to start in the large files, the PR checklist.
- `CONTEXT.md` — the domain vocabulary. Use its terms **verbatim**, in identifiers too, and respect
  its "Avoid" lists.
- `docs/ARCHITECTURE.md` — the map: crates, modules, ports, threads, one-way doors.
- `docs/PRINCIPLES.md` — the principles. Justify a design decision by naming the lens it rests on.
- `docs/adr/` — every decision, numbered; an amendment is in the same file.
- `docs/blast-radius.md` — every place agentlemancer writes, executes or signals outside its own
  data dir. A new boundary adds its row in the same change.
- `docs/labels.md` — the private labels (Arc N, Rule letters, journey numbers) that code comments
  still cite.

ADRs record decisions; the code implements them; descriptive documents (`README.md`, `docs/*`,
`CONTEXT.md`, `docs/ARCHITECTURE.md`) describe the code. If the code contradicts an accepted ADR, the
code has a bug. If a descriptive document contradicts the code, fix the document. Verify a document
against the code before acting on it.

"Human approval", wherever a rule below asks for it, means a maintainer's approval in the pull
request. You cannot give it yourself: stop and ask.

## Working here

- `PATH` needs `$HOME/.cargo/bin`; it may be absent in a non-login shell.
- With rust-analyzer available, prefer it to grep for definitions and references. Several files
  are thousands of lines long (`input.rs`, `reconcile.rs`, `cockpit.rs`); `CONTRIBUTING.md` names
  their entry points.
- Run the full gate as `scripts/battery-test.sh`, not as raw `cargo test`: a green `cargo test
  --workspace` prints thousands of lines. On green the script prints **one line** — `battery: GREEN`
  with the passed, failed and ignored counts and the path of the full log. On red it prints only the
  failing stage's errors and failing test names, then `battery: RED` and the log path. Read the log
  only when that is not enough.
- For a narrower loop: `cargo test -q -p <crate> [--test <file>] [<filter>]`, and
  `cargo clippy --workspace --all-targets -- -D warnings`. `cargo fmt` uses the default config.
- The `#[ignore]`d end-to-end journeys need a nightly WezTerm and `/bin/zsh`. Run them with
  `AGENTLEMANCER_E2E_REQUIRE=1` (`CONTRIBUTING.md` says why) or through `scripts/e2e-local.sh`;
  serially, always (`--test-threads=1`).
- Tests live beside what they test: inline `#[cfg(test)]` modules for pure functions, each crate's
  `tests/` for black-box acceptance, the journeys in `crates/agentlemancer-e2e/tests/`. Every test
  file opens with a module doc naming what it pins (its ADR, rule or acceptance item); write one for
  a new file.
- Dependencies are declared once in the workspace `Cargo.toml` and locked in `Cargo.lock`; CI builds
  `--locked`. The one exception is `unicode-segmentation`, pinned `=1.13.3` in
  `crates/agentlemancer-ui/Cargo.toml` (`docs/PRINCIPLES.md`, Boring Tech First). An addition is a
  reviewed decision. The toolchain is pinned in `rust-toolchain.toml`.
- Never commit `.arc/` (CI refuses it), and never put a host name, home path, private address or
  personal mail address in a file or a commit message: the identity census
  (`scripts/identity_census.py`) refuses them.

## Rules (excerpt — full text `docs/PRINCIPLES.md`)

- Prime directive: **do no harm to the observed; never lie about state.** Hooks installed into
  users' agent configs must be fire-and-forget, exit-0, never blocking; agentlemancer dying must
  affect nothing.
- No `unsafe` (forbidden), no async runtime, shell out to `wezterm`/`git` (never link), no panics
  on input; no `.unwrap()`/`.expect()` outside tests. Other programs' files are input and change
  under us by design — parse failures degrade honestly, never crash, never fabricate a state.
- Owned data at seams (`String`/`Vec`/`PathBuf`); newtype every id (`SessionId`, `PaneId`, …).
  Exhaustive matches on domain enums — no `_` arm.
- One-way doors (add-only, versioned, reviewed like public traits): the hook contract (command
  line in users' settings + event-file format), `state.json` schema, data-dir layout.
- Integration installs are explicit user commands: validate first, show exactly what is written,
  abort untouched on anything unexpected, uninstall cleanly (Fail at Install Time).
- Errors: `thiserror` per boundary; retriable-vs-terminal structural; **no silent failures** —
  best-effort surfaces record absence honestly (`None`/`Unknown`), never a plausible guess.
- **Another program's bytes reach a terminal only through the inert boundary** (ADR-0026). Obtain
  stdout/stderr through `agentlemancer::terminal`'s wrapper, never `io::stdout()` or a bare
  `println!`/`eprintln!` in `crates/agentlemancer` — a source-boundary test enforces this, and it is a
  spelling net, not a wall, so do not route around it. Mint each foreign value as
  `InertText::from_untrusted` **at the interpolation**, not at the write helper: once prose and
  foreign text are one buffer no policy can separate them. Read the formatting spec first — `{:?}`
  already escapes, `Path::display()` does not — and never encode twice.
- Licenses: cmux is GPL: **read it for ideas only — never copy code or assets**. herdr
  (<https://github.com/herdrdev/herdr>) is Apache-2.0; two artifacts are adapted from it, and
  copying from it is permitted **with attribution kept** in `NOTICE`.
- Warnings fixed immediately; lint/fmt config frozen (tighten-only without human approval).
- Every `pub` item has a doc comment stating what the signature cannot (`missing_docs` enforced).
- Tests: interface is the test surface; isolated, parallel-safe, own temp dirs — never the real
  `~/.claude`, opencode DB, or running WezTerm; wait on state, never `sleep`; never
  skip/disable/weaken a test without human approval.
