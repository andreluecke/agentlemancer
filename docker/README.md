# Running the end-to-end suite in Docker

`crates/agentlemancer-e2e` drives a real agentlemancer inside a **private headless WezTerm**. The image here
exists so that suite can run somewhere that has no GUI, no WezTerm installation to borrow, and no
developer's `~/.claude` to protect.

## This is the e2e gate — run it around a merge (decided 2026-09-09)

GitHub owns only the fast unit gate (`.github/workflows/ci.yml`). The e2e suite drives a real mux,
must run one test at a time (`--test-threads=1`), and is a **local Docker gate**. Its canonical
entrypoint is `scripts/e2e-local.sh`; run it before and after every squash-merge to `main`:

```sh
scripts/e2e-local.sh            # build the image and run the ignored e2e tests serially, twice
scripts/e2e-local.sh bridge     # one binary (e.g. J17); any file under crates/agentlemancer-e2e/tests/
```

The script runs every ignored e2e test (`#[ignore]` in `crates/agentlemancer-e2e`) **twice, once
per presentation** (`ADR-0051`): `AGENTLEMANCER_E2E_PRESENTATION=plain`, then `=immersive`, each
writing that `[theme] mode` into every test's config, so one behaviour is proved in both looks. Both
runs always happen; the script fails when either does. To see which tests a run covers, list them:

```sh
cargo test -p agentlemancer-e2e -- --ignored --list
```

What each test file needs. The image has everything in the first three rows; the last row is never
compiled unless asked for.

| Test file (`crates/agentlemancer-e2e/tests/`) | Needs |
|---|---|
| Every file not named below | A nightly WezTerm (`wezterm`, `wezterm-mux-server`) and `/bin/zsh`. Also `omp` on `PATH` for `omp_title_journey.rs` (J18's interactive phase), and `node` for `opencode_states_journey.rs` (J21's replay) when no `opencode` is on `PATH`. Tests that are not `#[ignore]`d need none of this. |
| `omp_fresh_journey.rs`, `omp_title_journey.rs`, `omp_sandbox.rs`, `opencode_states_journey.rs` | The above, plus `bwrap` and `AGENTLEMANCER_E2E_LOCAL_MODEL` (`host:port` of an OpenAI-compatible endpoint serving a model named `LOCAL`) for their live arms. Without the variable the live arms skip and the rest runs; `omp_sandbox.rs` also skips its sandbox check without `bwrap`. |
| `ledger_efficiency.rs` (the three motion controls), `raise_confirmation_journey.rs`, `spell_key_clash_footer_journey.rs`, `summon_journey.rs` | The first row, plus util-linux `script`. |
| `live_protocol` in `claude_ledger_journey.rs`, `omp_ledger_journey.rs` and `opencode_ledger_journey.rs`; all of `opencode_new_session_journey.rs` (J40); `desk_comparison`, `desk_comparison_motion` and `desk_calibration_the_gauge_passes_a_binary_against_itself` in `ledger_efficiency.rs` | Manual checks that need private captures or a LOCAL model: the `desk-checks` feature (`cargo test -p agentlemancer-e2e --features desk-checks -- --ignored --exact <name>`), plus what each one's `#[ignore]` reason names: a capture of a hand-driven Claude Code session, real opencode or omp with `bwrap` and the LOCAL model, or two retained release binaries over a frozen estate. Without them each fails (J40 only under `AGENTLEMANCER_E2E_REQUIRE=1`; otherwise it skips). |

The rest of this file documents the image the script builds.

## Locally

From the repository root:

```sh
docker build -f docker/e2e.Dockerfile -t agentlemancer-e2e .
docker run --rm agentlemancer-e2e
```

That runs every ignored e2e test once, one at a time, in the presentation each test's own config
chooses (absent → immersive). The manual checks in the table's last row are not compiled, so
nothing in it needs a prerequisite the image lacks; the script above is the gate. To run the unit
gate in the same image instead:

```sh
docker run --rm agentlemancer-e2e sh -c '
  cargo check --workspace --locked &&
  cargo test  --workspace --locked &&
  cargo clippy --workspace --all-targets --locked -- -D warnings &&
  cargo fmt --all --check'
```

Useful knobs (all read by the harness, `crates/agentlemancer-e2e/src/lib.rs`):

| Variable | Effect |
|---|---|
| `AGENTLEMANCER_E2E_REQUIRE` | already `1` in the image: a missing WezTerm — or a missing `/bin/zsh` — **fails** instead of skipping |
| `AGENTLEMANCER_E2E_PRESENTATION` | `plain` or `immersive`: the `[theme] mode` written into every test's config; unset leaves each config as the test wrote it; any other value fails setup. Tests-only — the production binary never reads it |
| `AGENTLEMANCER_E2E_TIMEOUT_MILLIS` | how long each `wait_for` condition has (default 15000) — raise it on a loaded CI runner |
| `AGENTLEMANCER_E2E_WEZTERM_DIR` | where to find `wezterm` and `wezterm-mux-server`, ahead of `PATH` |

```sh
docker run --rm -e AGENTLEMANCER_E2E_TIMEOUT_MILLIS=30000 agentlemancer-e2e
```

The image installs `zsh` as a requirement, not a convenience: agentlemancer execs every agent through
`/bin/zsh -l -i -c` (ADR-0010), so on a machine without it the harness skips every e2e test loudly
rather than pretending it exercised a spawn — and here, where `AGENTLEMANCER_E2E_REQUIRE=1`, it fails
instead. For the same reason it carries `nodejs` (J21's plugin replay when no opencode is on
`PATH`) and a checksum-verified `omp` (J18's interactive phase).

The image builds for whatever architecture Docker is running (Debian trixie, rust 1.99.0): the
`WEZTERM_VERSION` build argument selects the Ubuntu 24.04 `.deb`
(trixie has none of its own) for `amd64` or `arm64`, and any other `dpkg` architecture fails the
build loudly rather than installing something unpinned.

## What the container tests that a Mac run does not, and vice versa

These are two genuinely different runs of the same e2e suite, and both are worth having:

- **The container exercises the Linux/XDG paths.** `crate::paths` resolves agentlemancer's data dir
  through `$XDG_DATA_HOME` / `~/.local/share`, and `agentlemancer_system::ps` runs Linux `procps`
  (`ps -t … -o pid=,ucomm=,args=`, where `ucomm` is a compatibility alias and the kernel truncates
  the command name to 15 bytes rather than macOS's 16).
- **A native macOS run exercises `~/Library/Application Support`**, macOS `ps`, and the symlinked
  `/var/folders` temp directories that made the harness canonicalize its root in the first place.

Neither substitutes for the other. The canonical gate is the local Docker script above; the suite
is also runnable natively, still serially:

```sh
cargo build --workspace
AGENTLEMANCER_E2E_REQUIRE=1 cargo test -p agentlemancer-e2e -- --ignored --test-threads=1
```

## Isolation, in one paragraph

Nothing in this image or in a native run may touch a real WezTerm, a real `~/.claude`, real
opencode files, or a real agentlemancer data dir. Every e2e test starts its own `wezterm-mux-server` on
its own socket inside a per-test temp directory, and every child process — `wezterm cli`,
agentlemancer, the stub agent — is started with a cleared environment plus an explicit one pointing
`$WEZTERM_UNIX_SOCKET`, `$HOME`, `$XDG_DATA_HOME`, `$XDG_CONFIG_HOME` and `$AGENTLEMANCER_DATA_DIR`
into that directory. When any of that cannot be established the harness refuses to start; it never
falls back onto a real resource.
