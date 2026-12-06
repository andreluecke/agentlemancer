#!/bin/sh
# Run the end-to-end journeys locally, the way GitHub CI no longer can.
#
# The e2e suite drives a real WezTerm mux and must run one journey at a time; on GitHub's free
# 2-core runner every mux operation carries a large fixed latency and the full suite ran past
# four hours (decided 2026-09-09 to drop it from hosted CI). In the same Docker image on a
# developer machine it finishes in minutes. So this is the e2e gate: run it before and after every
# squash-merge to `main`.
#
# Usage, from the repository root:
#   scripts/e2e-local.sh                 # build the image and run all journeys, in both presentations
#   scripts/e2e-local.sh <test-binary>   # one binary, e.g. `bridge` or `snappy_tick`, in both
#
# Every run happens twice, once per presentation (`[theme] mode`, ADR-0051): the harness writes
# the mode named by AGENTLEMANCER_E2E_PRESENTATION into each test's config, so the same journeys
# prove the same behaviour in the plain look and the immersive one (Arc 20, S4 A7). Both
# runs always happen; the script fails when either fails.
#
# The manual checks that need private captures or a LOCAL model (`live_protocol` in the three
# ledger journeys, J40, and `desk_comparison`, `desk_comparison_motion` and
# `desk_calibration_the_gauge_passes_a_binary_against_itself` over retained binaries) are not
# compiled here: they sit behind the e2e crate's off-by-default `desk-checks` feature, so every
# ignored test this builds can pass in the image. `docker/README.md` lists what each test file
# needs.
#
# Requires Docker. The build context is the repository (a `.dockerignore` keeps it small).
set -eu

here=$(CDPATH= cd -- "$(dirname -- "$0")/.." && pwd)
cd "$here"

image=agentlemancer-e2e-local
echo "==> building $image from docker/e2e.Dockerfile"
docker build -f docker/e2e.Dockerfile -t "$image" .

# A generous per-wait budget so a busy laptop never flakes; every wait polls a condition and
# returns as soon as it is met, so a large budget costs nothing when things are healthy.
timeout_millis=${AGENTLEMANCER_E2E_TIMEOUT_MILLIS:-60000}

# `--no-fail-fast`, because the default stops at the first failing binary and reports the run as
# though the rest did not exist. One intermittent journey then hides the state of every journey
# after it, and the summary reads like a much smaller suite than the one that was asked for --
# a trap this project has now been caught by twice.
if [ "$#" -ge 1 ]; then
  echo "==> e2e binary: $1"
  selection="--test $1"
else
  echo "==> the full e2e suite (all journeys, one at a time)"
  selection=""
fi

# `--init` gives the container a real PID 1 that reaps orphans. Without it PID 1 is `cargo test`,
# which reaps nothing, so every process a journey kills stays a zombie for the life of the run --
# one suite left roughly thirty of them. This is hygiene, not a fix: the journeys must not depend
# on being reaped, and J15 asks `ps` for a process state rather than `kill -0` precisely because a
# zombie answers `kill -0` for as long as it is left unreaped.
failed=""
for presentation in plain immersive; do
  echo "==> presentation: $presentation"
  # $selection is deliberately unquoted: empty, or `--test <binary>` as two words.
  # shellcheck disable=SC2086
  if ! docker run --rm --init \
    -e AGENTLEMANCER_E2E_TIMEOUT_MILLIS="$timeout_millis" \
    -e AGENTLEMANCER_E2E_PRESENTATION="$presentation" \
    "$image" \
    cargo test -p agentlemancer-e2e --locked --no-fail-fast $selection -- \
      --ignored --test-threads=1; then
    failed="$failed $presentation"
  fi
done

if [ -n "$failed" ]; then
  echo "==> e2e FAILED in:$failed" >&2
  exit 1
fi
echo "==> e2e green in plain and immersive"
