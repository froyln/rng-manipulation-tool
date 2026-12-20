#!/usr/bin/env bash
# Run historical verification tools outside the working tree.
set -euo pipefail
if (( $# == 0 )); then
    echo "Usage: $0 COMMAND [ARGS...]" >&2
    exit 2
fi
repo=$(git -C "$(dirname "$0")" rev-parse --show-toplevel)
revision=9ee68839475a8d598667e861db457bcea73c1214
if ! git -C "$repo" cat-file -e "$revision^{commit}" 2>/dev/null; then
    echo "Historical checks require Git revision $revision. Fetch the full history first." >&2
    exit 1
fi
scratch=$(mktemp -d)
scratch=$(realpath "$scratch")
trap 'rm -rf -- "$scratch"' EXIT
git -C "$repo" archive "$revision" tools/rng_finder sources | tar -x -C "$scratch"
cd "$scratch/tools/rng_finder"
"$@"
