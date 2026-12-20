#!/usr/bin/env bash
# Build only the public Rust and Java sources in a disposable checkout.
set -euo pipefail
cd "$(dirname "$0")/.."
scratch=$(mktemp -d)
trap 'rm -rf -- "$scratch"' EXIT
tool="$scratch/rng-finder/tools/rng_finder"
harness="$PWD/tests"
copy=$(command -v cp)
compare=$(command -v cmp)
mkdir "$scratch/bin"
profile=debug
args=()
if [[ ${RNG_TEST_RELEASE:-0} == 1 ]]; then
    profile=release
    args+=(--release)
fi
app="$tool/desktop/target/$profile/rng-finder-desktop"
./package-standalone.sh > "$scratch/source.tar.gz"
./package-standalone.sh | cmp - "$scratch/source.tar.gz"
tar -xzf "$scratch/source.tar.gz" -C "$scratch"
if find "$scratch/rng-finder" \( -name '*.py' -o -name '*.pyc' -o -name '*.jar' -o -type l \) -print -quit | grep -q .; then
    echo "Unexpected standalone archive member" >&2
    exit 1
fi
for executable in cargo rustc rustdoc cc c++ ar as ld pkg-config java javac; do
    ln -s "$(command -v "$executable")" "$scratch/bin/$executable"
done
for linker in ld.bfd ld.lld ld.gold mold; do
    if command -v "$linker" >/dev/null; then ln -s "$(command -v "$linker")" "$scratch/bin/"; fi
done
for executable in /usr/bin/*-linux-gnu-{gcc,ar,ld}; do
    if [[ -x "$executable" ]]; then ln -s "$executable" "$scratch/bin/"; fi
done
# Test the packaging guard only in this extraction, before building.
cp ./package-standalone.sh "$tool/"
cd "$tool"
for binding in runtime-bindings.json generated-runtime{,-current}-binding.json \
    populated-{reference,dynamic,farm-runtime,context-runtime}-binding.json; do
    ln -s missing-profile "$binding"
    if ./package-standalone.sh > "$scratch/rejected.tar.gz" 2>"$scratch/guard.log"; then
        echo "Packager accepted $binding" >&2
        exit 1
    fi
    grep -Fq "registered checkout ($binding)" "$scratch/guard.log"
    [[ ! -s "$scratch/rejected.tar.gz" ]]
    rm -- "$binding"
done
rm -- package-standalone.sh
(
    export PATH="$scratch/bin"
    unset CARGO_TARGET_DIR RNG_PYTHON_WITCH RNG_PYTHON_BATCH RNG_PYTHON_EXPORT RNG_PYTHON_WORLD RNG_PYTHON_ASSEMBLY
    cargo build --locked --release
    cargo test --locked --release --test world_seed_cli --test worker_pipe
    cargo build --locked "${args[@]}" --manifest-path desktop/Cargo.toml
    cargo test --locked "${args[@]}" --manifest-path desktop/Cargo.toml --test embedded_export --test validation
    PATH="" RNG_DESKTOP_PLANS=1 target/release/rng-finder --fortune 12345 diamond 3 4 0 0 25 0 10 assembled >/dev/null
    [[ -s assembled/rng-combined.schematic && -s assembled/rng-combined-plan-160.txt ]]
    if printf '%s\n' '{"action":"arithmetic","request_path":"examples/arithmetic.json","output":"unbuilt"}' |
        "$app" --witch-worker > unbuilt.jsonl; then
        echo "Unregistered calculator ran" >&2
        exit 1
    fi
    [[ ! -e unbuilt ]]
    cargo run --locked --manifest-path witch/Cargo.toml --bin build-engines
    # A nested package must never resolve a rollback script from its parent.
    : > "$scratch/export_shared_detector.py"
    if RNG_PYTHON_ASSEMBLY=1 target/release/rng-finder --fortune 12345 diamond 3 4 0 0 25 0 10 rollback >rollback.log 2>&1; then
        echo "Packaged CLI accepted an unavailable rollback worker" >&2
        exit 1
    fi
    "$app" --version
    if (unset RNG_MINECRAFT_CLASSPATH
        GRADLE_USER_HOME="$scratch/empty" "$app" --preflight > readiness.json); then
        echo "Preflight accepted a missing Minecraft runtime" >&2
        exit 1
    else
        [[ $? == 1 ]]
    fi
    report=$(<readiness.json)
    [[ $report == *'"Generated cleanup": "unavailable:'* ]]
    [[ $report == *'"Conventional": "ready '* ]]
    [[ $report == *'"Explicit arithmetic": "ready '* ]]
    # Validation must stay inside the worker even without an interpreter or MCP.
    if printf '%s\n' '{"action":"search","mode":"Fortune","values":{"seed":""},"output":"invalid"}' |
        "$app" --batch-worker > invalid.jsonl; then
        echo "Empty search seed was accepted" >&2
        exit 1
    fi
    test ! -e invalid
    printf '{"action":"arithmetic","request_path":"examples/arithmetic.json","output":"result"}\n' | "$app" --witch-worker
    printf '{"action":"export","source":"result","destination":"."}\n' | "$app" --witch-worker

    request='{"action":"arithmetic","request_path":"examples/arithmetic.json","output":"identity-retry"}'
    for source in java_runtime/src/lib.rs world/src/lib.rs; do
        backup="$scratch/arithmetic-source"
        "$copy" -p -- "$source" "$backup"
        printf '\n// Standalone arithmetic identity test.\n' >> "$source"
        status=0
        printf '%s\n' "$request" | "$app" --witch-worker > identity.jsonl || status=$?
        "$copy" -p -- "$backup" "$source"
        "$compare" "$backup" "$source"
        event=$(<identity.jsonl)
        if [[ $status != 1 || $event != *'"kind":"error"'* || $event != *'implementation changed'* ]]; then
            printf 'Arithmetic worker did not reject the changed %s identity.\n' "$source" >&2
            exit 1
        fi
        [[ ! -e identity-retry && ! -L identity-retry ]]
    done
    printf '%s\n' "$request" | "$app" --witch-worker > identity-retry.jsonl
    event=$(<identity-retry.jsonl)
    [[ $event == *'"kind":"result"'* ]]
    for artifact in arithmetic-result.json arithmetic-result.txt arithmetic-snapshot.json; do
        "$compare" "result/$artifact" "identity-retry/$artifact"
    done
)
grep -q 'cargo run --locked --manifest-path tools/rng_finder/witch/Cargo.toml --bin build-engines' unbuilt.jsonl
grep -q 'Unset RNG_PYTHON_ASSEMBLY' rollback.log
[[ ! -e rollback ]]
if [[ $profile == release ]]; then
    ./launch-local.sh --version
fi
grep -q '"field":"seed"' invalid.jsonl
grep -q -- '-1155484576' arithmetic-result.txt
cmp result/arithmetic-result.json arithmetic-result.json
if [[ ${RNG_TEST_WINDOW:-0} == 1 ]]; then
    RNG_TEST_DESKTOP="$app" "$harness/check_native_window.sh"
    RNG_TEST_TERRAIN_WINDOW=1 RNG_TEST_DESKTOP="$app" "$harness/check_native_window.sh"
fi
if [[ ${RNG_TEST_MCP:-0} == 1 ]]; then
    RNG_TEST_TOOL="$tool" "$harness/legacy.sh" python3 tests/check_cli_cancel.py
    RNG_TEST_TOOL="$tool" RNG_TEST_DESKTOP="$app" \
        "$harness/legacy.sh" python3 tests/check_native_processes.py
    RNG_TEST_TOOL="$tool" RNG_TEST_DESKTOP="$app" "$harness/legacy.sh" python3 -u tests/check_native_desktop.py
fi
# Only the disposable extraction receives a synthetic registered marker.
sha256sum target/{schedule,pass,advanced}.json > before.sha256
printf '{}\n' > runtime-bindings.json
if witch/target/debug/build-engines > builder.log 2>&1; then
    echo "Standalone setup accepted registered bindings" >&2
    exit 1
fi
grep -q 'Registered checkout detected' builder.log
sha256sum -c before.sha256
if "$app" --preflight > registered.json; then
    echo "Registered runtime silently fell back to standalone discovery" >&2
    exit 1
fi
for check in "Generated cleanup" "Native palette" "Quad schedules" "Quad perimeter" "Explicit arithmetic" "Advanced Witch" "Embedded workers"; do
    grep -Fq "$check"'": "unavailable:' registered.json
done
if printf '%s\n' '{"action":"arithmetic","request_path":"examples/arithmetic.json","output":"blocked"}' |
    "$app" --witch-worker > blocked.jsonl; then
    echo "Registered checkout accepted a standalone calculation" >&2
    exit 1
fi
grep -q 'Registered checkout detected' blocked.jsonl
[[ ! -e blocked ]]
echo "Clean standalone build, arithmetic export and registration isolation passed."
