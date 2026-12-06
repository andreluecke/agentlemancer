# The end-to-end suite in a box: a Linux workspace build plus a real WezTerm, so the journeys in
# `crates/agentlemancer-e2e` can run somewhere that has no GUI and no developer's state to protect.
#
# Build and run from the repository root:
#
#   docker build -f docker/e2e.Dockerfile -t agentlemancer-e2e .
#   docker run --rm agentlemancer-e2e
#
# Layers are ordered cheapest-to-invalidate: apt, then the manifests and a stub source tree (so
# every external dependency is *compiled* into the image), then the real sources. Editing a `.rs`
# file rebuilds only this workspace's crates.

# trixie and rust 1.99.0: bookworm's git 2.39.5 cannot `git worktree add -b` on a commit-less bare
# repository (agentlemancer-system/tests/repo_probe.rs), and 1.99.0 is the pinned toolchain
# (rust-toolchain.toml).
FROM rust:1.99.0-trixie

# WezTerm, pinned. `wezterm-mux-server` is what the harness starts; `wezterm` is the client every
# `wezterm cli` call and agentlemancer itself go through. The two must come from one installation — a
# client talking to a mismatched server surfaces as an unexplained timeout inside a journey.
#
# **WezTerm NIGHTLY is agentlemancer's requirement**, and this image follows it (decided 2026-08-25).
# The requirement is the maintainer's: agentlemancer is developed against nightly, so the reference
# environment should install what developers and users actually run rather than a release nobody
# has.
#
# **Correction, 2026-08-25 — the evidence first given for this bump was WRONG, and is withdrawn.**
# This comment claimed `j6b_the_portal_spawn_path` failed here because the pinned `20240203`
# lacked behaviour present in newer WezTerm. That was a bad inference from one data point per
# platform. Measured afterwards: the image installs nightly `20260825-181117-568f4ffa` — *newer*
# than the development machine's `20260810` — and j6b **still fails in the full suite**, while
# **passing 3/3 when run alone in this same image**. So it is neither a version nor a platform
# difference; it is an unsynchronized assertion in the journey itself, losing a race under
# full-suite timing.
#
# **The cost of `nightly`, stated rather than hidden: this is not a reproducible pin.** It is a
# moving tag, so two builds a week apart install different WezTerms and an upstream change can turn
# CI red with no commit of ours. The mitigation is visibility, not pinning: the `wezterm --version`
# call at the end of this layer prints the resolved build into the CI log — which is exactly how
# the mistaken diagnosis above was caught. If the churn ever costs more than the coverage is worth,
# pin a dated nightly here and treat the bump as a reviewed edit.
ARG WEZTERM_VERSION=nightly

# `procps` is not optional: agentlemancer's `ProcessInspector` shells out to `ps` and its Banish to
# `/bin/kill`, and neither is in the base image. `git` backs the repository probe behind Groups.
# `zsh` is likewise not optional since ADR-0010: every Summon and Resurrect execs its agent
# through `/bin/zsh -l -i -c`, so without it this image would skip (or, with
# `AGENTLEMANCER_E2E_REQUIRE=1`, fail) every journey that spawns anything. Debian installs it at
# `/usr/bin/zsh`, which `/bin` is a symlink to — the absolute path agentlemancer uses.
# `nodejs`: J21 replays the measured opencode sequence through the generated TUI plugin under node
# when no opencode binary is on PATH (Arc 14); without node it fails, by design.
# WezTerm: there is no Debian 13 .deb; the Ubuntu 24.04 build is the t64-era one whose Depends
# (libc6>=2.39, libssl3t64) trixie satisfies — apt refuses loudly if it does not.
RUN set -eux; \
    apt-get update; \
    apt-get install -y --no-install-recommends ca-certificates curl git procps zsh nodejs; \
    arch="$(dpkg --print-architecture)"; \
    case "$arch" in \
      amd64) deb="wezterm-${WEZTERM_VERSION}.Ubuntu24.04.deb" ;; \
      arm64) deb="wezterm-${WEZTERM_VERSION}.Ubuntu24.04.arm64.deb" ;; \
      *) echo "no pinned WezTerm .deb for dpkg architecture ${arch}" >&2; exit 1 ;; \
    esac; \
    curl -fsSLo /tmp/wezterm.deb \
      "https://github.com/wez/wezterm/releases/download/${WEZTERM_VERSION}/${deb}"; \
    apt-get install -y --no-install-recommends /tmp/wezterm.deb; \
    rm -f /tmp/wezterm.deb; \
    rm -rf /var/lib/apt/lists/*; \
    wezterm --version; \
    wezterm-mux-server --version; \
    test -x /bin/zsh; \
    node --version

# omp: J18's phase 5 drives a real interactive omp. Pinned to one tested release and verified
# against that release's SHA256SUMS.txt.
ARG OMP_VERSION=18.8.6
RUN set -eux; \
    case "$(dpkg --print-architecture)" in \
      amd64) asset=omp-linux-x64 ;; \
      arm64) asset=omp-linux-arm64 ;; \
      *) echo "omp: unsupported architecture" >&2; exit 1 ;; \
    esac; \
    base="https://github.com/can1357/oh-my-pi/releases/download/v${OMP_VERSION}"; \
    cd /tmp; \
    curl -fsSLo "${asset}" "${base}/${asset}"; \
    curl -fsSLo SHA256SUMS.txt "${base}/SHA256SUMS.txt"; \
    grep "  ${asset}\$" SHA256SUMS.txt > omp.sha256; \
    sha256sum -c omp.sha256; \
    install -m 0755 "${asset}" /usr/local/bin/omp; \
    rm -f "${asset}" SHA256SUMS.txt omp.sha256; \
    HOME=/tmp/omp-version omp --version; rm -rf /tmp/omp-version

# A non-root user, because some of the workspace's own tests assert on a directory they cannot
# write to — and root ignores directory permissions, which would turn those tests into silent
# passes. The e2e journeys do not need root either.
RUN useradd --create-home --shell /bin/bash agentlemancer
ENV CARGO_HOME=/home/agentlemancer/.cargo
WORKDIR /work
RUN chown -R agentlemancer:agentlemancer /work /home/agentlemancer
USER agentlemancer

# --- dependency layer -----------------------------------------------------------------------
# Manifests plus a stub source tree: enough for Cargo to resolve and *compile* every external
# dependency, and invalidated only when a `Cargo.toml` or the lockfile changes.
COPY --chown=agentlemancer:agentlemancer Cargo.toml Cargo.lock ./
COPY --chown=agentlemancer:agentlemancer crates/agentlemancer/Cargo.toml crates/agentlemancer/
COPY --chown=agentlemancer:agentlemancer crates/agentlemancer-agents/Cargo.toml crates/agentlemancer-agents/
COPY --chown=agentlemancer:agentlemancer crates/agentlemancer-core/Cargo.toml crates/agentlemancer-core/
COPY --chown=agentlemancer:agentlemancer crates/agentlemancer-e2e/Cargo.toml crates/agentlemancer-e2e/
COPY --chown=agentlemancer:agentlemancer crates/agentlemancer-event-log/Cargo.toml crates/agentlemancer-event-log/
COPY --chown=agentlemancer:agentlemancer crates/agentlemancer-store/Cargo.toml crates/agentlemancer-store/
COPY --chown=agentlemancer:agentlemancer crates/agentlemancer-system/Cargo.toml crates/agentlemancer-system/
COPY --chown=agentlemancer:agentlemancer crates/agentlemancer-testkit/Cargo.toml crates/agentlemancer-testkit/
COPY --chown=agentlemancer:agentlemancer crates/agentlemancer-ui/Cargo.toml crates/agentlemancer-ui/
RUN set -eux; \
    for crate in crates/*/; do mkdir -p "${crate}src"; : > "${crate}src/lib.rs"; done; \
    mkdir -p crates/agentlemancer/src/bin crates/agentlemancer-e2e/tests; \
    echo 'fn main() {}' > crates/agentlemancer/src/main.rs; \
    echo 'fn main() {}' > crates/agentlemancer/src/bin/gentle.rs; \
    : > crates/agentlemancer-e2e/tests/journeys.rs; \
    cargo build --workspace --locked; \
    rm -rf crates

# --- the workspace itself -------------------------------------------------------------------
COPY --chown=agentlemancer:agentlemancer . .

# `touch` before building, and it is load-bearing rather than defensive.
#
# The dependency layer above compiled every workspace crate from a STUB tree whose `lib.rs` files
# are empty, then deleted those sources — but their build artifacts stay in `target/`. Cargo
# decides freshness by mtime, and `COPY` stamps each file with its mtime from the build context,
# which is *older* than the artifacts the stub build just produced. Cargo therefore considers the
# real sources fresh and keeps the empty stub libs.
#
# The failure that causes is deeply misleading: the crate's own binaries are new files, so they
# compile — and then fail with `cannot find 'playground' in 'agentlemancer_e2e'` and
# `unresolved import 'agentlemancer_system::portal'`, as though modules that plainly exist on disk had
# been deleted. Nothing points at the cache. (Measured 2026-08-25: this is exactly why CI's e2e
# job had never once been green.)
RUN find . -name '*.rs' -newermt '1970-01-01' -exec touch {} +
# A debug build, so the agentlemancer binary carries the e2e probe J16 reads the sidebar through
# (`crates/agentlemancer/src/run/e2e_probe.rs`); `cargo test -p agentlemancer-e2e` below does not
# rebuild that binary, so this build is the one the journeys drive.
RUN cargo build --workspace --locked

# A missing WezTerm makes `Harness::start` skip, which inside *this* image would be a green run
# that tested nothing. Setting this turns that skip into a failure.
ENV AGENTLEMANCER_E2E_REQUIRE=1

# The journeys, one at a time. The standard gate (`check`/`test`/`clippy`/`fmt`) is a separate
# concern and runs on the host — see `docker/README.md` for the command that runs it here too.
# `--no-fail-fast` so one intermittent journey cannot truncate the suite and make the run report
# as though the journeys after it did not exist.
CMD ["cargo", "test", "-p", "agentlemancer-e2e", "--locked", "--no-fail-fast", "--", "--ignored", "--test-threads=1"]
