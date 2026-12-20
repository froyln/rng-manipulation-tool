#!/usr/bin/env bash
# Reproduce historical Cargo metadata without touching active engines.
set -euo pipefail
if [[ $# != 3 || ! $2 =~ ^[0-9a-f]{64}$ ]]; then
    echo "Usage: $0 NAME EXPECTED_SHA256 NEW_OUTPUT_FILE" >&2
    exit 2
fi
name=$1 expected=$2 output=$3
case "$name" in
    # The original pass cursor predates the Slime model.
    quad_pass) revision=e3ed89ef01ca651d256826af7085b75da64096c7 ;;
    quad_schedule|advanced_pass) revision=4e4dc7d8422a2a87683498f17c71a1ad03cf993e ;;
    *) echo "Unsupported cursor" >&2; exit 2 ;;
esac
if [[ -e $output || -L $output ]]; then
    echo "Output already exists" >&2
    exit 1
fi
source_dir=$(cd -- "$(dirname -- "$0")" && pwd)
work=$(mktemp -d)
pending=
cleanup() {
    if [[ -n $pending ]]; then rm -f -- "$pending"; fi
    rm -rf -- "$work"
}
trap cleanup EXIT
git -C "$source_dir" --no-replace-objects archive "$revision" Cargo.toml Cargo.lock src examples |
    tar -xf - -C "$work"
(
    cd "$work"
    unset RUSTFLAGS CARGO_ENCODED_RUSTFLAGS RUSTC_WRAPPER RUSTC_WORKSPACE_WRAPPER
    export CARGO_HOME="$PWD/cargo-home" CARGO_BUILD_BUILD_DIR="$PWD/target"
    cargo build --offline --locked --target-dir target --example "$name"
)
binary="$work/target/debug/examples/$name"
actual=$(sha256sum < "$binary")
actual=${actual%% *}
echo "candidate SHA-256 $actual" >&2
if [[ $actual != "$expected" ]]; then
    echo "Digest mismatch. No output created." >&2
    exit 1
fi
pending=$(mktemp -- "$(dirname -- "$output")/.cursor.XXXXXXXX")
cat -- "$binary" > "$pending"
chmod 755 -- "$pending"
# Link atomically without replacing an existing path, including a symlink.
ln -T -- "$pending" "$output"
