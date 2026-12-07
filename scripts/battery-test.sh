#!/bin/sh
# The full battery, quiet on green.
#
# A green `cargo test --workspace` prints thousands of lines, and every reader of them (a person or
# a coding agent) pays to read them; worse, output capped mid-run cannot tell a partial pass from a
# complete one. So: on success this prints ONE summary line for the whole battery (the test counts,
# then clippy, fmt, rustdoc and deny) and keeps the full log; on failure it prints only what failed.
#
# Usage:  scripts/battery-test.sh [--log <path>]
# Exit:   0 = every stage green. Non-zero = something failed, and it was printed.
#
# Stages: test, clippy (zero-warning gate), fmt, rustdoc, deny (CI's dependency gate).
set -eu

LOG="${TMPDIR:-/tmp}/agentlemancer-battery-$$.log"
while [ $# -gt 0 ]; do
    case "$1" in
        --log) LOG="$2"; shift 2 ;;
        *) printf 'battery-test: unknown argument: %s\n' "$1" >&2; exit 2 ;;
    esac
done

export PATH="$HOME/.cargo/bin:$PATH"

# Never colour the log. People and agents read it, and an escape sequence in a diagnostic is the
# very thing this repository is trying to stop shipping.
CARGO_TERM_COLOR=never; export CARGO_TERM_COLOR

# macOS: xcrun picks the highest-numbered SDK, and MacOSX27.0.sdk declares an architecture the
# linker cannot parse -- every link fails while `cargo check` still passes, because it never links.
# Pin the newest SDK that works, but never override an SDKROOT the caller already chose.
if [ "$(uname -s)" = "Darwin" ] && [ -z "${SDKROOT:-}" ]; then
    for sdk in /Library/Developer/CommandLineTools/SDKs/MacOSX26.5.sdk \
               /Library/Developer/CommandLineTools/SDKs/MacOSX26.sdk; do
        if [ -d "$sdk" ]; then SDKROOT="$sdk"; export SDKROOT; break; fi
    done
fi

: > "$LOG"
failed=0

stage() {
    name="$1"; shift
    printf -- '--- %s ---\n' "$name" >> "$LOG"
    if "$@" >> "$LOG" 2>&1; then
        return 0
    fi
    printf 'battery: %s FAILED\n\n' "$name" >&2
    # Only what failed: the compiler's own error/warning blocks, and any failing test names.
    awk -v stage="--- $name ---" '
        $0 == stage { on = 1; next }
        /^--- / { on = 0 }
        on && (/^error/ || /^warning/ || /^thread .* panicked/ || /^failures:/ || /^test .* FAILED/ || /^ *[0-9]+ (passed|failed)/ || /panicked at/)
    ' "$LOG" > "$LOG.slice" 2>/dev/null || true
    # A red report with no detail is worse than none: if the filter matched nothing, the failure
    # was a shape this script does not know, so fall back to the tail of that stage rather than
    # leaving the reader with a bare "FAILED".
    if [ -s "$LOG.slice" ]; then
        cat "$LOG.slice" >&2
    else
        printf '(no recognised error lines; last 40 lines of the stage)\n' >&2
        awk -v stage="--- $name ---" '
            $0 == stage { on = 1; next }
            /^--- / { on = 0 }
            on
        ' "$LOG" | tail -40 >&2
    fi
    rm -f "$LOG.slice"
    failed=1
    return 0
}

# The cargo-deny CI pins (.github/workflows/ci.yml, "Install cargo-deny 0.20.2"): bump both together.
DENY_VERSION=0.20.2

# CI's blocking dependency gate (advisories, licences, bans, sources; deny.toml), run as CI runs it,
# so a new advisory turns this red before a push rather than after. It fetches the advisory
# database each run: offline, or without cargo-deny, the stage fails and says why. A battery that
# skipped the check could not honestly say GREEN.
deny_check() {
    if [ "$(cargo deny --version 2>/dev/null)" != "cargo-deny $DENY_VERSION" ]; then
        # One line: the failure report shows only lines starting with `error`.
        printf 'error: cargo-deny %s is required (found: %s); run: cargo install cargo-deny --version %s --locked\n' \
            "$DENY_VERSION" "$(cargo deny --version 2>/dev/null || echo none)" "$DENY_VERSION"
        return 1
    fi
    cargo deny --color never --locked check
}

stage test    cargo test --workspace --no-fail-fast
stage clippy  cargo clippy --workspace --all-targets -- -D warnings
stage fmt     cargo fmt --all -- --check --color=never
stage rustdoc env RUSTDOCFLAGS=-Dwarnings cargo doc --workspace --no-deps
stage deny    deny_check

if [ "$failed" -ne 0 ]; then
    printf 'battery: RED. Full log: %s\n' "$LOG" >&2
    exit 1
fi

# Green: one line, and the numbers that matter.
summary=$(grep -hE '^test result:' "$LOG" | awk '
    { for (i = 1; i <= NF; i++) {
        if ($i == "passed;")  p += $(i-1)
        if ($i == "failed;")  f += $(i-1)
        if ($i == "ignored;") g += $(i-1)
    } }
    END { printf "%d passed / %d failed / %d ignored", p, f, g }')
printf 'battery: GREEN — %s; clippy 0; fmt clean; rustdoc 0; deny ok. Log: %s\n' "$summary" "$LOG"
