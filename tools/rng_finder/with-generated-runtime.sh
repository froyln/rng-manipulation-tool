#!/usr/bin/env bash
# Run one read-only query with the original host dependencies in a private mount namespace.
set -euo pipefail
if [[ $# != 6 && $# != 8 ]]; then
    echo "Usage: $0 TRUSTED_PACKAGE_ROOT REGISTERED_TOOL inventory|clearance|slime MODE_OR_LIMIT PLAN SCHEMATIC" >&2
    echo "       $0 TRUSTED_PACKAGE_ROOT REGISTERED_TOOL population Iron|Gold PLAN SCHEMATIC EVIDENCE_DIR NEW_OUTPUT_DIR" >&2
    exit 2
fi
base=$(cd -- "$(dirname -- "$0")" && pwd -P)
packages=$(realpath -e -- "$1")
tool=$(realpath -e -- "$2")
plan=$(realpath -e -- "$5")
schematic=$(realpath -e -- "$6")
mounts=()
worker=("$base/batch/target/release/registered-generated" "$tool" /tmp "$3" "$4" /tmp/plan /tmp/input.schematic)
libraries=(--overlay-src /usr/lib --overlay-src "$packages/usr/lib" --ro-overlay /usr/lib)
if [[ $3 == slime && $# == 6 ]]; then
    if ! grep -qx 'Target: slime' "$plan"; then
        echo "Expected a Slime plan with explicit spawn attempts." >&2
        exit 2
    fi
    libraries=(--ro-bind "$packages/usr/lib/jvm/java-8-openjdk" /usr/lib/jvm/java-8-openjdk
               --ro-bind "$packages/etc/java-8-openjdk/security/java.security" /etc/java-8-openjdk/security/java.security)
    worker[3]=clearance
elif [[ $# == 8 ]]; then
    [[ $3 == population ]] || exit 2
    evidence=$(realpath -e -- "$7")
    destination=$(realpath -e -- "$(dirname -- "$8")")
    name=$(basename -- "$8")
    checkout=$(dirname -- "$(dirname -- "$tool")")
    for path in "$destination" "$evidence"; do
        if [[ ! -d $path || "$path/" == "$checkout/"* || "$checkout/" == "$path/"* ]]; then
            echo "Choose dedicated writable directories outside the registered checkout." >&2
            exit 2
        fi
    done
    [[ $name != . && $name != .. && $name != / ]] || exit 2
    mounts=(--bind "$evidence" /mnt --bind "$destination" /run)
    worker=("$base/batch/target/release/registered-population" "$tool" /mnt "$4" /tmp/plan /tmp/input.schematic "/run/$name")
fi
exec bwrap --die-with-parent --unshare-net --ro-bind / / --dev /dev --proc /proc \
    "${libraries[@]}" \
    --ro-bind "$packages/usr/bin/python3.14" /usr/bin/python3.14 \
    --ro-bind "$packages/etc/ca-certificates/extracted/java-cacerts.jks" /etc/ca-certificates/extracted/java-cacerts.jks \
    --tmpfs /tmp --ro-bind "$plan" /tmp/plan --ro-bind "$schematic" /tmp/input.schematic \
    "${mounts[@]}" --setenv PATH '' --chdir /tmp -- "${worker[@]}"
