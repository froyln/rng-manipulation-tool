#!/usr/bin/env bash
# Emit a reproducible Linux source archive. Build in its final location.
set -euo pipefail
cd "$(dirname "$0")/../.."
tool=tools/rng_finder
# Keep this list aligned with rng_batch::has_registration. A broken link
# still marks the checkout as registered.
for binding in runtime-bindings.json generated-runtime{,-current}-binding.json \
    populated-{reference,dynamic,farm-runtime,context-runtime}-binding.json; do
    if [[ -e "$tool/$binding" || -L "$tool/$binding" ]]; then
        echo "Refusing to package a registered checkout ($binding)." >&2
        exit 1
    fi
done
shopt -s globstar
files=(README.md THIRD_PARTY.md docs/VALIDATION.md docs/WATER_TRANSPORT.md docs/interface/IMPLEMENTATION.md
    "$tool"/{README.md,launch-local.sh,Cargo.toml,Cargo.lock,desktop/build.rs}
    "$tool"/{LegacyPalette,StrictGaussian,TerrainScan}.java
    "$tool"/reference/{bullet-hopper-grid,command-autosave-detector-1.12,command-tile-tick-grid-1.12,xcom-shared-detector-grid}.schematic
    "$tool"/examples/{advanced_pass,mwr_arithmetic,quad_pass,quad_schedule}.rs
    "$tool"/examples/{advanced-witch-form,advanced-witch-general-positive-form,advanced-witch,arithmetic,example-positive-search,example-request,ref02-native-profile,strict-runtime}.json
    "$tool"/tests/{mob-output-native,slime-chunks}.tsv
    "$tool"/tests/{nether_cli_removed,worker_pipe,world_seed_cli}.rs "$tool"/desktop/tests/{embedded_export,validation}.rs "$tool"/tests/fixtures/workers_v1/validation.json "$tool"/batch/tests/validate_populated.rs
    "$tool"/src/**/*.rs)
for crate in batch desktop java_runtime litematic terrain witch worker world; do
    files+=("$tool/$crate"/{Cargo.toml,Cargo.lock} "$tool/$crate"/src/**/*.rs)
done
for file in "${files[@]}"; do
    if [[ ! -f "$file" || -L "$file" || "$(realpath -- "$file")" != "$(pwd -P)/$file" ]]; then
        echo "Missing or indirect package input: $file" >&2
        exit 1
    fi
done
printf '%s\0' "${files[@]}" | LC_ALL=C sort -z |
    tar --null --no-recursion --mtime=@0 --owner=0 --group=0 --numeric-owner \
        --mode='u+rwX,go+rX,go-w' --transform='s,^,rng-finder/,' -cf - -T - | gzip -n
