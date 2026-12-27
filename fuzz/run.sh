#!/bin/sh
# Build every fuzz target and run each one for a short time.
#
# Usage: fuzz/run.sh [seconds per target, default 60] [target...]
#
# Needs a nightly toolchain and cargo-fuzz (cargo install cargo-fuzz). New
# inputs are collected in fuzz/corpus and failures in fuzz/artifacts; both are
# ignored by git. Turn each failure into an ordinary regression test.
set -eu
cd "$(dirname "$0")"

seconds=${1:-60}
[ $# -gt 0 ] && shift
[ $# -gt 0 ] || set -- $(cargo +nightly fuzz list)

failed=""
for target in "$@"; do
    cargo +nightly fuzz build "$target"
    mkdir -p "corpus/$target"
    cargo +nightly fuzz run "$target" "corpus/$target" "seeds/$target" -- \
        -max_total_time="$seconds" -timeout=20 -rss_limit_mb=2048 -max_len=65536 ||
        failed="$failed $target"
done
if [ -n "$failed" ]; then
    echo "Failed:$failed" >&2
    exit 1
fi
