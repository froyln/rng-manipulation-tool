#!/usr/bin/env bash
# Exercise the public baseline cursor builder without installing its output.
set -euo pipefail

tool=$(cd "$(dirname "$0")/.." && pwd -P)
scratch=$(mktemp -d)
trap 'rm -rf -- "$scratch"' EXIT
export TMPDIR="$scratch"
engine=advanced_pass
out="$scratch/$engine"

reject() {
    if bash "$tool/rebuild-cursor.sh" "$engine" "$1" "$2" \
        >"$scratch/stdout" 2>"$scratch/stderr"; then
        printf 'Cursor rebuild unexpectedly accepted %s\n' "$2" >&2
        exit 1
    fi
}

reject "$(printf '%064d' 0)" "$out"
[[ ! -e "$out" && ! -L "$out" ]]
diagnostic=$(<"$scratch/stderr")
if [[ ! $diagnostic =~ candidate[[:space:]]SHA-256[[:space:]]([0-9a-f]{64}) ]]; then
    printf 'Cursor mismatch did not report a candidate digest:\n%s\n' "$diagnostic" >&2
    exit 1
fi
digest=${BASH_REMATCH[1]}
bash "$tool/rebuild-cursor.sh" "$engine" "$digest" "$out"
[[ -f "$out" && ! -L "$out" && -x "$out" && -s "$out" ]]
printf '%s  %s\n' "$digest" "$out" | sha256sum --check --status

existing="$scratch/existing"
printf 'keep existing file\n' > "$existing"
reject "$digest" "$existing"
[[ -f "$existing" && ! -L "$existing" ]]
printf 'keep existing file\n' | cmp - "$existing"

link="$scratch/linked-output"
ln -s "$existing" "$link"
reject "$digest" "$link"
[[ -L "$link" && $(readlink "$link") == "$existing" ]]
printf 'keep existing file\n' | cmp - "$existing"

dangling="$scratch/dangling-output"
absent="$scratch/no-target"
ln -s "$absent" "$dangling"
reject "$digest" "$dangling"
[[ -L "$dangling" && $(readlink "$dangling") == "$absent" && ! -e "$absent" ]]

printf 'Cursor rebuild digest verification and output preservation passed.\n'
