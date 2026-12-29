#!/bin/sh
# Build every fuzz target and run each one for a short time.
#
# Usage: fuzz/run.sh [seconds per target, default 60] [target...]
#
# Needs a nightly toolchain and cargo-fuzz (cargo install cargo-fuzz). New
# inputs are collected in fuzz/corpus and failures in fuzz/artifacts; both are
# ignored by git. Turn each failure into an ordinary regression test.
#
# The address sanitizer looks for memory errors, which need unsafe code. FOP
# itself has none, so the targets for layout, which look for panics, hangs and
# broken promises, run without it, without the checks of unsafe code in the
# standard library and without tracing every comparison. That makes fuzz_flow
# several times as fast.
set -eu
cd "$(dirname "$0")"

seconds=${1:-60}
[ $# -gt 0 ] && shift
[ $# -gt 0 ] || set -- $(cargo +nightly fuzz list)

failed=""
for target in "$@"; do
    options=""
    flags=${RUSTFLAGS:-}
    case $target in
    fuzz_flow | fuzz_layout)
        options="--sanitizer none --no-trace-compares"
        flags="$flags -Zub-checks=no"
        ;;
    esac
    # shellcheck disable=SC2086 # several options
    RUSTFLAGS=$flags cargo +nightly fuzz build $options "$target"
    mkdir -p "corpus/$target"
    # shellcheck disable=SC2086
    RUSTFLAGS=$flags cargo +nightly fuzz run $options "$target" "corpus/$target" "seeds/$target" -- \
        -max_total_time="$seconds" -timeout=20 -rss_limit_mb=2048 -max_len=65536 ||
        failed="$failed $target"
done
if [ -n "$failed" ]; then
    echo "Failed:$failed" >&2
    exit 1
fi
