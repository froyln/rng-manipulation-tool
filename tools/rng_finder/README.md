# RNG finder

See the repository [README](../../README.md) for build, runtime setup, use and tests.

## Rust migration

Run the [repository build steps](../../README.md#build-and-launch) first.
Use the repository root unless a section specifies another working directory.

### Historical checks and reference preparation

The CLI and desktop use Rust workers and Java runtime helpers. Python
comparisons and reference preparation scripts are available through a
full Git checkout with Python 3.11 or later. The runner extracts revision
`9ee6883` into a temporary tree and runs the command from its
`tools/rng_finder` directory. It removes the tree when the command finishes.

```sh
tools/rng_finder/tests/legacy.sh python3 -B tests/check_rust_assembly.py
```

Commands in the temporary tree see the pinned Rust and Python sources.
Build the binaries a historical script needs in the same invocation,
or pass absolute paths to current binaries where the harness supports
an override. Use absolute paths for input files and directories outside
the temporary tree. For Bubblewrap checks that replace `/tmp`, set
`TMPDIR` to a writable absolute path outside `/tmp`.

```sh
tools/rng_finder/tests/legacy.sh bash -ec '
  cargo build --release --locked
  python3 -B tests/check_cli_cancel.py
'
```

The reference assets are already prepared for ordinary use. For example,
to reproduce the historical tile-grid preparation and retain its output,
set `OUTPUT_DIR` to an existing directory outside the temporary tree.

```sh
tools/rng_finder/tests/legacy.sh bash -ec '
  python3 -B reference/prepare_tile_grid.py
  cp -- reference/command-tile-tick-grid-1.12.schematic \
    reference/command-autosave-detector-1.12.schematic "$1/"
' bash "$OUTPUT_DIR"
```

Use the same runner for `reference/prepare_shared_detector.py` and
`reference/prepare_bullet_grid.py`. The latter needs the local MCP runtime
and the private source Litematic. [Source attribution](../../THIRD_PARTY.md).

### Runtime checks

Run `tools/rng_finder/launch-local.sh --preflight` after the release build.
The launcher never builds engines or changes registrations. The check returns
1 when a standalone prerequisite fails or a worker override is active.
A ready Witch engine can still lack the exact Java build for a particular
StrictMath request. Read the details for that mode.

A checkout with `runtime-bindings.json` requires its registered validator.
The standalone Java classpath resolver, Witch worker and engine builder
stop even when the binding is unreadable or points to a missing file.
Keep registered installations and the standalone package in separate trees.

For an existing registered installation, run the read-only file audit from
the standalone repository. Supply the registered tool directory and an
independently trusted arithmetic profile digest.

```sh
cargo run --locked --release --manifest-path tools/rng_finder/batch/Cargo.toml \
  --bin audit-registered -- "$REGISTERED_TOOL_DIR" "$TRUSTED_PROFILE_SHA256"
```

The audit checks calculator freshness and registered file identities.
The `Arithmetic laboratory` row checks the registered world settings,
entity reset policy, evidence digest format and both full height columns.
It compares all 225 distinct chunk positions with the sample order in
`stage3-evidence/manifest.json`. A changed order also invalidates the
arithmetic snapshot check. The independently supplied profile digest pins
the source identity. The audit does not replay the native experiment.

The separate `Arithmetic request` row checks the selected request against
the pinned manifest. It covers event IDs, prior references, owners, seed and
draw bounds, chunk order and column metadata, plus supplied replay draws
and evidence IDs. Unsupported oracle consumption makes the row unavailable.
The `Arithmetic draws` row uses Rust to count raw draws against the shared
budget, including rejected bounded draws. It checks each explicit
`continues` link against the previous event's RNG owner and ending state.
Independent entries need no link. Supplied replay outcomes consume no draws.
These checks do not launch the registered calculator or validate its results.
Engine and runtime identities must still pass separately.
The current and legacy generated dependency rows check the file lists
independently, even if the Python identity check fails. Only a matching
binding and pinned profile can supply paths. Each row counts changed and
unreadable files separately. The current profile also checks its declared
links. These lists can overlap with each other and the dynamic population
profile, so their failure totals are not additive. A passing file list
does not activate a runtime.

When the legacy binding or slime eligibility file exists, the audit checks
the legacy runtime, slime evidence and native predicate separately from ordinary
generated cleanup. A current runtime receipt alone cannot verify slime eligibility.
It reports the static populated receipt and dynamic population dependencies
separately when their bindings exist. A valid static receipt covers only
its recorded columns and seed.
It exits nonzero on mismatches. It never executes the inspected checkout,
restores files, approves new identities or replaces the registered validator.

To test an explicit request, append `--arithmetic-request "$REQUEST_JSON"`
to the audit command. Rust checks the request, laboratory profile, engine
and artifact identities before and after calculation. It builds the desktop
result event, JSON report, text plan and snapshot in memory. The audit
reports byte counts for completed calculations and exits nonzero for
unavailable results. It writes no artifacts and leaves desktop routing
unchanged.

To inspect a saved registered arithmetic result, append
`--arithmetic-snapshot "$RESULT_DIRECTORY"` to the audit command. The
directory must contain `arithmetic-snapshot.json`, `arithmetic-result.json`
and `arithmetic-result.txt`. The audit follows the snapshot's absolute
request path, which can differ from the desktop default. It requires the
same independently trusted profile digest and approved registry entry.
It checks both output hashes and the request bytes before and after
checking the registered dependencies. A changed binding, duplicate JSON
key, missing output, extra output key or symlink in place of a result
makes the snapshot unavailable.

Rust replays the validated request and compares the complete event list,
including supplied outcomes, owner transitions, bounded draws, rejections,
pack lengths and chunk coordinates. A draw budget failure or unsupported
oracle branch must match the exact completed prefix, event ID and reason.
All later inputs still undergo structural validation. The text plan must contain the matching mode label,
laboratory warning and JSON report. This verifies consistency with the
supplied inputs. It cannot prove who produced the snapshot or establish
native gameplay outcomes. The audit leaves the export directory untouched.

### Registered base generation

Build the Linux CLI in the standalone checkout. Supply a registered tool
directory and an existing scratch directory outside its checkout.

```sh
cargo build --locked --release --manifest-path tools/rng_finder/batch/Cargo.toml --bin registered-generated
scanner=tools/rng_finder/batch/target/release/registered-generated
"$scanner" "$REGISTERED_TOOL" "$SCRATCH" clearance 0 "$PLAN" "$SCHEMATIC"
"$scanner" "$REGISTERED_TOOL" "$SCRATCH" inventory Iron "$PLAN" "$SCHEMATIC"
```

Clearance returns JSON with `accepted` and the terrain report. A rejected
candidate is a completed query. Inventory accepts `Iron` or `Gold` and
reports the column count and predicted random-tick removals. The plan and
schematic dimensions must agree. Generation excludes population, world
history and saved edits. These commands never update a world or export a
candidate. The registered scanner runs one guarded Java process per query
and removes the temporary run directory on completion or cancellation.
Missing profiles, changed dependencies and unsupported slime evidence
stop the query. No standalone terrain fallback is available.

The original current profile still pins the Python installation as file
evidence. The Rust worker hashes those files without starting Python.
On Linux with Bubblewrap overlay support, the optional wrapper can run
against a trusted root assembled from the matching signed system packages.
It mounts the supplied `usr/lib`, `usr/bin/python3.14` and
`etc/ca-certificates/extracted/java-cacerts.jks` read-only and gives the
worker a private temporary directory and empty `PATH`. Only use a trusted
root because it supplies the dynamic loader before Rust can check hashes.
Keep the executable and registered tool outside `/tmp` for this wrapper.

```sh
tools/rng_finder/with-generated-runtime.sh "$PACKAGE_ROOT" "$REGISTERED_TOOL" \
  inventory Gold "$PLAN" "$SCHEMATIC"
TMPDIR="$PWD" tools/rng_finder/tests/legacy.sh bash -ec '
  cargo build --locked --release --manifest-path batch/Cargo.toml --bin registered-generated
  python3 -B tests/check_registered_generated.py "$1" --package-root "$2"
' bash "$REGISTERED_TOOL" "$PACKAGE_ROOT"
```

The independent comparison uses standalone MCP as its oracle. It checks
two clearance limits, cancellation and rerun, and Iron and Gold reports
with their respective runtime identities.

Slime clearance requires the legacy Java 8 runtime and its own evidence.
Supply a separate trusted package root with the complete
`usr/lib/jvm/java-8-openjdk` tree, `etc/java-8-openjdk/security/java.security`,
`usr/bin/python3.14` and `etc/ca-certificates/extracted/java-cacerts.jks`.
The wrapper mounts only these paths read-only for this query. All remaining
host files must match their registered hashes. The Python executable is
checked as data. The current and legacy profiles pin different versions
of the same paths, so run their checks in separate namespaces.

```sh
tools/rng_finder/with-generated-runtime.sh "$LEGACY_ROOT" "$REGISTERED_TOOL" \
  slime 0 "$SLIME_PLAN" "$SCHEMATIC"
TMPDIR="$PWD" tools/rng_finder/tests/legacy.sh bash -ec '
  cargo build --locked --release --manifest-path batch/Cargo.toml --bin registered-generated
  python3 -B tests/check_registered_generated.py "$1" --legacy-root "$2"
' bash "$REGISTERED_TOOL" "$LEGACY_ROOT"
```

The Slime comparison checks the complete report for an accepted spawn list
and a rejected one. A Slime plan without explicit attempts must fail.

### Opt-in registered Witch desktop

To test the registered Witch routes, build the desktop in the standalone
tree. Pass the registered tool directory and four independently trusted
SHA-256 digests. Use the arithmetic profile, schedule-v5 registration,
perimeter-v9 registration and advanced-witch-v7 registration in that order.

```sh
cargo build --locked --manifest-path tools/rng_finder/desktop/Cargo.toml --features registered-witch
tools/rng_finder/desktop/target/debug/rng-finder-desktop --registered-witch \
  "$REGISTERED_TOOL" "$ARITHMETIC_SHA256" "$SCHEDULE_SHA256" "$PASS_SHA256" "$ADVANCED_SHA256"
```

To check the selected profiles without opening a window, replace
`--registered-witch` with `--preflight-registered-witch` and keep the same
five arguments. The command prints one JSON object and exits nonzero
if any check fails. It runs no external calculator, Java process or world
generation. It verifies the default arithmetic request in memory, the
schedule registration, and local cursor compatibility for each pass action.
Search also checks the registered validation scope. Advanced requires the
same perimeter registration selected for this session. The desktop checks
this parent digest again on Advanced calculation and export.

By default the registered worker compares the standalone engines with the
registered digests. To use independently rebuilt cursors, set
`RNG_REGISTERED_ENGINE_DIR` to an absolute, resolved directory outside the
registered checkout. Use the same environment for preflight and calculation.
Provide regular executable files named `quad_pass` for scene and perimeter
requests, `quad_pass` and `quad_schedule` for search, or `advanced_pass`
and `quad_schedule` for Advanced. See [Rebuild historical Rust cursors](#rebuild-historical-rust-cursors).

Missing files, symlinks and digest mismatches stop the selected request.
The Linux worker executes a private anonymous copy of the verified cursor
through `/proc/self/fd` and rechecks staged inputs before publishing.
The reset engine serves as an identity check for native schedule calculations.
This option leaves standalone runs, registration checks, the arithmetic
calculator and the separate schedule action unchanged.

The separate `strict_math` row checks the pinned JDK files. A cursor may
match even when StrictMath is unavailable. A ready cursor alone cannot
establish that an individual request or laboratory template will work.
The preflight does not replace calculation and export checks.

The window title identifies a registered Witch session. Startup checks
argument format. Each calculation and export checks its own files and
digest. A mapped window alone does not establish runtime readiness.
The active Witch draft selects the same validator for calculation and export.
A failed registered request stops without retry. Other modes keep their
standalone routes. Keep temporary and result directories outside the
registered tree. Omit the flag for ordinary standalone operation.

Run these checks from the repository root after building the local engines
and the debug desktop with `registered-witch`. The Python harness builds
pinned comparison workers and uses disposable registrations. The window
test requires Xvfb.

```sh
export RNG_TEST_REGISTERED_DESKTOP="$PWD/tools/rng_finder/desktop/target/debug/rng-finder-desktop"
tools/rng_finder/tests/legacy.sh bash -ec '
  cargo run --locked --manifest-path witch/Cargo.toml --bin build-engines
  cargo build --locked --manifest-path batch/Cargo.toml --features rng-witch \
    --bin registered-quad --bin registered-pass
  python3 -B tests/check_registered_quad.py
  python3 -B tests/check_registered_pass.py
'
RNG_TEST_DESKTOP="$RNG_TEST_REGISTERED_DESKTOP" RNG_TEST_REGISTERED_WINDOW=1 tools/rng_finder/tests/check_native_window.sh
```

A local cache can hold the three verified public builds in
`tools/rng_finder/target/verified-runtime/engines` and an extracted JDK
under the sibling `jdk8` directory. The matching Arch Linux x86-64 packages
were `jdk8-openjdk` and `jre8-openjdk-headless` version `8.512.u09-1`.
Verify both package signatures before extraction. The local cache is
ignored by Git, excluded from the source archive and removed by
`cargo clean`. To select this layout from the repository root, set

```sh
runtime="$PWD/tools/rng_finder/target/verified-runtime"
export RNG_PINNED_JDK8_HOME="$runtime/jdk8"
export RNG_REGISTERED_ENGINE_DIR="$runtime/engines"
export RNG_REGISTERED_CALCULATOR_CACHE=1
```

To exercise live registrations from the standalone tree, run the optional
verification harness with the same four trusted digests. It runs desktop
workers with an empty `PATH`, compares each exported pair with its staged
bytes in a disposable directory, and exits nonzero on any unavailable
preflight row. For each route the test attempts a second export to the same
directory, changes each staged result file and removes each snapshot in turn.
Every changed selection must fail without publishing files. Restoring the
staged bytes must allow a fresh export. These checks cover transport and
registration gates.
Use the separate reference fixtures for numerical parity.

```sh
tools/rng_finder/tests/legacy.sh python3 -B tests/check_registered_live.py \
  --desktop "$PWD/tools/rng_finder/desktop/target/debug/rng-finder-desktop" \
  "$REGISTERED_TOOL" "$ARITHMETIC_SHA256" "$SCHEDULE_SHA256" "$PASS_SHA256" "$ADVANCED_SHA256"
```

Append `--metrics` to time two fresh runs of each registered calculation
and export. For a smaller Linux protocol comparison, build the release
desktop with `registered-witch` and run this from the repository root.

```sh
GIT_DIR="$(git rev-parse --absolute-git-dir)" \
  RNG_TEST_DESKTOP="$PWD/tools/rng_finder/desktop/target/release/rng-finder-desktop" \
  tools/rng_finder/tests/legacy.sh python3 -B tests/check_registered_baseline.py
```

The comparison extracts seven Python modules from a historical Git object
and uses synthetic inputs.

### Locate pinned JDK 8 installations

For the standalone OpenJDK 8u514 profile, set `RNG_PINNED_JDK8U514_HOME`
to an absolute, resolved installation directory. The worker checks every
digest from `examples/strict-runtime.json` and rejects files that resolve
outside the directory. This setting does not select a different Gaussian
backend or enable 8u514 in registered requests that exclude it. To check
the relocated executable paths and raw Java results, run

```sh
RNG_PINNED_JDK8U514_HOME="$CURRENT_JDK" cargo test --locked \
  --manifest-path tools/rng_finder/witch/Cargo.toml pinned_current_gaussian_vectors -- --ignored
```

#### Legacy JDK 8

If the system JDK has changed, set `RNG_PINNED_JDK8_HOME` to an absolute,
resolved directory containing a trusted installation of the exact original
JDK. Keep its directory layout intact, including the relative link from
`bin/java` to `jre/bin/java`. Use a private directory outside the registered checkout.
The legacy Gaussian worker and registered arithmetic worker check the
original SHA-256 identities for Java, javac, rt.jar, tools.jar and libjvm.so.
Every relocated file must resolve inside that directory. Use trusted signed
packages because the JVM also loads files outside the five pinned inputs.

Both overrides leave the installed JDK and registration files unchanged.
Unset either variable to restore system lookup for its own profile.
To check Gaussian results after running `build-engines`, run this command
from the repository root with the variable set.

```sh
cargo test --locked --manifest-path tools/rng_finder/witch/Cargo.toml \
  pinned_legacy_gaussian_vectors -- --ignored
```

### Read-only calculator caches

Set `RNG_REGISTERED_CALCULATOR_CACHE=1` for registered arithmetic and Quad
schedule workers to verify preserved binaries when the active examples
have changed. Use the same setting for registered desktop preflight,
calculation and export. Each worker reads its expected SHA-256 from the
pinned profile or registration and requires the corresponding executable
under the registered tool directory.

| Calculator | Required cache entry |
| --- | --- |
| Arithmetic | `target/arithmetic-engines/<sha256>/mwr_arithmetic` |
| Quad schedule | `target/quad-schedule-engines/<sha256>/quad_schedule` |

Both calculators run in Rust. Neither executes the preserved binary or
writes to the registered checkout. Missing, indirect, non-executable or
changed entries fail the request even when the active binary matches.
All source, dependency and request checks remain in force. Unset the
variable to require active binaries again. The installation audit still
reports active file drift. Pass cursors use the separate
`RNG_REGISTERED_ENGINE_DIR` setting.

### Registered arithmetic worker

Build the opt-in Linux worker from the standalone workspace with
`cargo build --locked --manifest-path tools/rng_finder/batch/Cargo.toml --bin registered-arithmetic`.
Start `tools/rng_finder/batch/target/debug/registered-arithmetic` with the
registered tool directory and independently trusted profile SHA-256 as its
two arguments. The worker reads one JSON line and emits desktop JSON events.

* `{"action":"arithmetic","request_path":"/path/request.json","output":"/outside/new-result"}`
  stages the report, plan and snapshot together. The parent must exist and
  the final directory must be new. The worker checks the staged snapshot
  before publishing all three files with one Linux rename.
* `{"action":"export","source":"/outside/new-result","destination":"/outside/export"}`
  requires an existing destination directory. It writes the verified JSON
  and text pair exclusively and checks the source again before committing.
  A collision, cancellation or changed snapshot rolls back new files.

Both actions require output outside the registered checkout. The worker
checks the same registered identities as the audit and never runs a
registered executable. Desktop routing remains unchanged until the live
profile and parity checks pass. Use the audit for read-only checks.

### Registered Quad schedules

Build the optional Linux worker with the shared Witch scheduler enabled.

```sh
cargo build --locked --manifest-path tools/rng_finder/batch/Cargo.toml \
  --features rng-witch --bin registered-quad
tools/rng_finder/batch/target/debug/registered-quad "$REGISTERED_TOOL" "$SCHEDULE_REGISTRATION_SHA256"
```

Supply the independently trusted SHA-256 of the registered
`research/multiple-witch/schedule-v5/registration.json`. Each process
accepts one desktop JSON line. Use `quad_schedule` with the form in
`values` and a fresh `output` directory, or `export` with `source` and
`destination`. The output restrictions match the registered arithmetic
worker. Rust checks the registration and listed files before and after
calculation or export. It computes schedules without launching the inspected
engine. A mismatch stops the request. Schedules describe input states only.

The historical Quad comparison checks Python events, file bytes,
cancellation, retry, registration changes and export rollback with a
disposable registration. [Registered Witch desktop checks](#opt-in-registered-witch-desktop).

### Registered scene and perimeter worker

Build `registered-pass` with the same Cargo command as `registered-quad`,
changing the binary name. Build the local engines with `build-engines`
before calculating. The worker accepts one JSON line per invocation.

- `quad_scene` takes a `scene` object and a fresh `output` directory.
- `quad_perimeter` takes a `request_path` and a fresh `output` directory.
- `quad_perimeter_search` and `advanced_witch` take a `request_path`, a fresh
  `output` directory and optional desktop form `values`.
- `export` takes a source result directory and an existing destination.
  It accepts saved results from all four actions.

Candidate search and Advanced comparison require matching reset engine
digests. Search reads the registered perimeter-v7 validation file and
checks its digest and scope. Evidence covers only six fixed synthetic
points. It does not validate the current request or sustained yield.
Advanced comparison checks the Advanced cursor identity and the parent
registration. Laboratory form mode requires the registered template and
example form to match the local files.

Keep output outside the registered checkout. Calculation requires an
existing parent directory. Rust verifies the selected cursor against
the registered engine digest before starting it. For `pinned_jdk8` the local
StrictGaussian source and JDK profile must also match the registered inputs.
The registered policy excludes `pinned_jdk8u514`. A mismatch stops the request.
The worker validates the staged result and rechecks the registration before
publishing the directory atomically.

```sh
tools/rng_finder/batch/target/debug/registered-pass "$REGISTERED_TOOL" "$REGISTRATION_SHA256" <<'EOF'
{"action":"quad_perimeter","request_path":"/path/request.json","output":"/outside/result"}
EOF
```

```sh
tools/rng_finder/batch/target/debug/registered-pass "$REGISTERED_TOOL" "$REGISTRATION_SHA256" <<'EOF'
{"action":"export","source":"/path/result","destination":"/outside/export"}
EOF
```

Supply the independently trusted SHA-256 of the perimeter-v9 registration.
For Advanced results supply the advanced-witch-v7 registration digest
instead. Its parent digest must match the installed perimeter registration.
The worker verifies the registered files, original request binding when
applicable, result schema, snapshot identities and both output hashes.
It rechecks the source after copying and rolls back on failure. The JSON
limit is 16 MiB for Advanced results and 128 MiB for other results.
Text plans have a 128 MiB limit. Export checks file consistency and does
not recalculate candidate scores or run the inspected checkout's engines.

The historical Pass comparison checks calculation events, snapshots and
exports with public Python fixtures in a temporary checkout.
[Registered Witch desktop checks](#opt-in-registered-witch-desktop). The search fixture supplies the
registered evidence text and synthetic metadata with the registered scope.
Advanced comparisons omit platform, CPU, elapsed time and peak memory from
the equality check.

### Rebuild historical Rust cursors

Run from a Git checkout containing the public history. Supply an independent
registration digest and a new filename in an existing scratch directory.

```sh
tools/rng_finder/rebuild-cursor.sh advanced_pass "$TRUSTED_ENGINE_SHA256" "$SCRATCH/advanced_pass"
```

The helper builds offline in a temporary directory. It uses the original
Cargo manifest and lockfile at `4e4dc7d` for `advanced_pass` and
`quad_schedule`, and the pre-Slime revision `e3ed89e` for `quad_pass`.
A mismatch prints the candidate digest and exits without publishing a file.
Keep the original pin even when only compiler metadata differs. Successful
builds leave active workers, caches and registrations unchanged.

Toolchain selection happens before invocation. For the Linux x86-64 advanced
cursor, the matching build used Arch Rust and Cargo 1.100.1, GCC 16.2.1
(20261122), glibc 2.44+r78 startup objects, LLVM libraries and LLD 23.1.5.
When using isolated toolchain files, expose the LLVM libraries to rustc via
`LD_LIBRARY_PATH` and select the startup objects and linker with the C
compiler's `-B` options. Selecting only the historical linker can change
the resulting digest. Both older cursors matched their full registered
digests with Rust 1.92.0, its bundled LLD, GCC 16.2.1 (20260810) and
glibc 2.44+r78 startup objects. The compiler wrapper selected a directory
with GCC's `crtbeginS.o`, `crtendS.o`, `libgcc.a` and `libgcc_eh.a` plus
glibc's `Scrt1.o`, `crti.o` and `crtn.o` using `-B`. Mixing in the current
system `Scrt1.o` changed the final binary digest.

### Registered engine recovery

Use `restore-engine` only with an independently verified engine digest from
the matching registration. Stop builds and workers in that checkout first.
Active restoration accepts `quad_schedule` or `mwr_arithmetic`. This example checks
the cache without writing files.

```sh
cargo run --locked --release --manifest-path tools/rng_finder/batch/Cargo.toml \
  --bin restore-engine -- "$REGISTERED_TOOL_DIR" quad_schedule "$TRUSTED_ENGINE_SHA256"
```

Appending `--apply` preserves an existing binary under
`target/runtime-preserved/<old-sha256>/`, validates the replacement in a
temporary file, then atomically installs it under `target/debug/examples/`.
If the arithmetic cache is missing, the command also looks for an executable
`mwr_arithmetic-*` Cargo example whose bytes match the supplied digest.
Only `--apply` can populate the cache and restore the active executable.
The command rejects symbolic links and damaged backups. It cannot repair
a changed Java or Python installation. Repeat the registered audit and
the installation's own validator after restoration.

To provision only a missing cache entry, supply the source repository root
with `--provision-from`. The destination is the first argument. The example
below performs a dry run.

```sh
cargo run --locked --release --manifest-path tools/rng_finder/batch/Cargo.toml \
  --bin restore-engine -- "$DESTINATION_TOOL_DIR" quad_pass "$TRUSTED_ENGINE_SHA256" \
  --provision-from "$SOURCE_ROOT"
```

Provisioning supports `quad_pass`, `quad_schedule` and `mwr_arithmetic`.
With `--apply` last, it copies one verified executable from the source's
`tools/rng_finder/target/` cache into the corresponding destination cache.
It leaves the source and `debug/examples/` untouched. An existing cache
entry must already match. Obtain the digest independently for each engine.
Provisioning never launches the supplied binary or changes a registration.

### Standalone verification

Run the full package check from a Linux development checkout with MCP
configured. The Python harness stays outside the extracted application.

```sh
RNG_TEST_RELEASE=1 RNG_TEST_WINDOW=1 RNG_TEST_MCP=1 \
  tools/rng_finder/tests/check_standalone.sh
```

The default check compares two source archives byte for byte, builds the
release CLI and debug desktop with only build tools and the JDK on PATH,
and tests CLI assembly with an empty PATH, embedded export, missing setup,
invalid input and arithmetic. It checks that each registered binding marker
blocks packaging even as a dangling link. A synthetic registration in the
disposable extraction must block local setup without replacing engine records.

- `RNG_TEST_RELEASE=1` builds the release desktop and checks the launcher.
- `RNG_TEST_WINDOW=1` checks standalone and registered terrain windows under Xvfb. Install
  xauth, xdotool, a C compiler and X11 development headers for this check.
- `RNG_TEST_MCP=1` traces CLI and desktop processes and exercises generated
  and saved-world searches. It requires Linux child tracing, Python for the
  harness and a configured Minecraft runtime.

With the release CLI and desktop built in the current checkout, the archived
harness can trace their child processes on Linux. Run from the repository
root. The full trace requires MCP and the local Witch engines.

```sh
RNG_TEST_TOOL="$PWD/tools/rng_finder" \
  tools/rng_finder/tests/legacy.sh python3 -B tests/check_native_processes.py
```

Append `--cli-only` to trace the five CLI cases without MCP. The CLI
receives an empty PATH. The harness checks world reads, searches, Witch
calculations, exports, cancellation and retry. For direct Fortune search
and batch enumeration it holds the calculator at startup and signals only
the worker. Both cases must reap the calculator within two seconds,
publish no result and leave the private temporary directory empty. The
Rust `worker_pipe` tests cover cancellation during a partial line and a
blocked write.

The versioned public event comparisons use the pinned CLI and desktop.

```sh
tools/rng_finder/tests/legacy.sh bash -ec '
  cargo build --release --locked
  cargo run --locked --manifest-path witch/Cargo.toml --bin build-engines
  cargo build --release --locked --manifest-path desktop/Cargo.toml
  python3 -B tests/check_worker_baseline.py
  RNG_TEST_DESKTOP="$PWD/desktop/target/release/rng-finder-desktop" \
    python3 -B tests/check_witch_baseline.py
'
```

The standalone package check also runs the desktop harness against the
extracted build. The harness prepares disposable Iron and Gold saves.
Each desktop process can find only Java and javac on PATH. The harness
checks a direct Fortune search, exported hashes for all four ordinary
modes, generated inventory before and after selecting a save and the saved
census. It verifies that both saves retain their original contents.

The batch and Witch workers check for cancellation every 50 ms while
waiting for Java helpers and their compiler. On Linux the desktop test
suspends a live JVM during Fortune clearance, Iron inventory and Gold
saved-world palette conversion. It signals only the batch worker, which
must reap the suspended JVM, remove the temporary request and report
cancellation within the desktop's two-second grace period. A retry must
export successfully and preserve the original save.

### CLI assembly

`rng-finder --world-seed SAVE_DIRECTORY` uses the desktop save reader and prints
one signed decimal seed. It performs no terrain scan or cleanup.

On Linux, Ctrl+C or SIGTERM during native export requests cancellation at the
next assembly checkpoint. Before the final rename, cancellation rolls back
files created by the current run and preserves unrelated files. SIGKILL
bypasses cleanup. Verify both signals and retry in place against the
current release CLI from the repository root.

```sh
RNG_TEST_TOOL="$PWD/tools/rng_finder" \
  tools/rng_finder/tests/legacy.sh python3 -B tests/check_cli_cancel.py
```

Mob, Fortune, Iron, scheduled Gold and exact Gold use the shared Rust assembler.
The CLI keeps its original component, combined schematic and plan filenames.
The desktop requests additional placement plans for every supported height.
Moving all components by the same Y offset leaves local block coordinates,
inventories and entities unchanged. The desktop reuses the combined schematic.

The historical differential test builds both pinned comparators and runs
the pinned Rust CLI with an empty executable search path. It compares
every decoded tag and both plans, then checks a late file collision and retry.

```sh
tools/rng_finder/tests/legacy.sh python3 -B tests/check_rust_assembly.py
```

Two consecutive local release runs per case gave the following measurements.
Each invocation started a new process. OS caches were not cleared. Peak RSS
is the maximum reported by Linux wait4 across the two runs. These samples
cover assembly and calculation, excluding desktop and terrain processing.

| Case | Route | First / second (ms) | Peak RSS (KiB) |
| --- | --- | --- | --- |
| Fortune, seed 12345, radius 25 | Python assembly | 1338 / 1631 | 111404 |
| Fortune, same inputs | Rust | 267 / 280 | 38412 |
| Scheduled Gold, seed 12345, center −10000, −10000, radius 25 | Python assembly | 790 / 601 | 178140 |
| Scheduled Gold, same inputs | Rust | 70 / 89 | 33628 |

### Desktop searches and world inspection

The standalone desktop launches its own executable with `--batch-worker` for
Mob, Fortune, Iron and Gold. It streams candidate rows, validates selections
against the active batch and settings fingerprint, and retains the selected
artifact pair. The same worker accepts the earlier single-result `search`
request. It checks up to 64 candidates in order and returns the first
collision-free placement. Java provides fresh terrain worlds and the block palette.
The embedded `--world-worker` reads the selected Overworld seed. Iron and
Gold inspect saved Anvil chunks read-only, including tick flags, connected
lava and protected build geometry. Missing chunks or invalid saves stop the
affected calculation. A saved census cannot establish future RNG behavior.

With only a sealed static population reference installed, direct searches
and selected batch rows use Rust for seed-only Iron and scheduled Gold.
The worker pins the profile at startup and checks it again before publishing.
A missing seed or uncovered footprint produces an explicit availability
warning. A damaged registration stops preparation. Saved-world and exact
Gold requests do not use static population. Preflight verifies the sealed
receipt when a static locator is present.

For historical direct and batch parity, use the same local MCP runtime
for both pinned workers. The tests compare progress, placement plans and
decoded schematic contents. The direct search test also covers skipping
the first candidate.

```sh
tools/rng_finder/tests/legacy.sh bash -ec '
  cargo build --locked --release
  cargo build --locked --release --manifest-path batch/Cargo.toml
  python3 -B tests/check_rust_search.py
  python3 -B tests/check_rust_batch.py
  python3 -B tests/check_rust_inventory.py
'
```

### Worker measurements

The archived Linux harness can repeat the original comparisons after
building the pinned release desktop and engine registrations. The direct
search suite needs MCP. Each successful measurement also checks output
parity.

```sh
tools/rng_finder/tests/legacy.sh bash -ec '
  cargo build --release --locked
  cargo run --locked --manifest-path witch/Cargo.toml --bin build-engines
  cargo build --release --locked --manifest-path desktop/Cargo.toml
  python3 -B tests/measure_workers.py --repeats 2
  RNG_TEST_DESKTOP="$PWD/desktop/target/release/rng-finder-desktop" \
    RNG_SEARCH_METRICS=1 python3 -B tests/check_rust_search.py
'
```

The worker benchmark covers saved-world inspection, export, arithmetic,
Quad schedules, scenes, perimeter, candidate search and both Advanced
profiles. For Advanced it verifies each snapshot against the report and
result bytes, then compares trajectories, summary, progress and registration
identities with host and timing fields excluded. Save inspection checks
the exact event, directory contents, level bytes and modification times.

Each sample starts a new process. First and repeat runs retain OS caches.
Both harnesses launch a fresh measurement process for each worker so
previously decoded results do not inflate subsequent RSS readings.
Linux `wait4` reports peak RSS in KiB. This can include memory inherited
from the test harness and does not sum memory across concurrent processes.

### Witch calculators

The embedded `--witch-worker` handles input schedules, arithmetic, explicit
scenes, perimeter calculations, Advanced Witch comparisons and their snapshot
exports. Rebuild local engine registrations after changing source files.

Keep one calculation per result directory. Export rejects conflicting
pass, schedule and arithmetic snapshots. For perimeter and Advanced results,
the worker checks the original request file before and after copying.
It reads the result schema from the bytes being exported, so removing
request bindings or Advanced registration records fails validation.
These checks catch inconsistent files. They cannot authenticate a result
and snapshot rewritten together.

The worker uses nonblocking pipes to exchange scene requests and replies
with Quad and Advanced pass engines. It checks cancellation and the active
comparison deadline while waiting for either pipe or for the engine to exit.
The [standalone process trace](#standalone-verification) holds each engine
at startup, signals only the worker and checks that the worker reaps the
engine within two seconds. It retries the same request and verifies the
exported result.

The Rust builder records the calculator binaries and checks the source
files, manifests and lockfiles of the finder, Witch, Java runtime and
world crates before and after compilation. Advanced results report worker
CPU usage in `conditions.rust_cpu_seconds`. Host, timing and memory
measurements vary across runs. The historical differential test compares
trajectories and scores separately from these measurements.

```sh
tools/rng_finder/tests/legacy.sh bash -ec '
  cargo run --locked --manifest-path witch/Cargo.toml --bin build-engines
  cargo build --locked --manifest-path desktop/Cargo.toml
  python3 -B tests/check_rust_witch.py
'
```

### Terrain and native palettes

The desktop links the Rust terrain and palette helpers. They compile the
Java sources into separate cached directories under `target/java-helpers`.
Registered generated-runtime profiles use their dedicated validators.

To compare the pinned helpers with the historical Python implementations,
configure MCP and run the following from the repository root.

```sh
tools/rng_finder/tests/legacy.sh bash -ec '
  cargo build --release --locked --manifest-path terrain/Cargo.toml
  cargo build --release --locked --manifest-path litematic/Cargo.toml
  python3 -B tests/check_rust_terrain.py
  python3 -B tests/check_rust_litematic.py
'
```

### Live finite population on Linux

The optional Rust CLI runs a bounded native population capture for a
seed-only Iron or scheduled Gold plan. It reads the registered profile and
keeps the attempt ledger, JVM output and failure diagnostics in a dedicated
external directory. Use disposable evidence storage outside the checkout.
The worker enforces the registered target and resource limits and checks
the current profile again after capture. An unavailable dynamic producer
cannot fall back to base generation.

From the repository root, build the worker and its independent validation
command. The wrapper uses the same trusted host package root as the
registered base generation checks. Supply existing writable evidence and
output parent directories. The final result directory must be new.

```sh
cargo build --release --locked --manifest-path tools/rng_finder/batch/Cargo.toml \
  --bin registered-population --bin validate-populated
tools/rng_finder/with-generated-runtime.sh "$PACKAGE_ROOT" "$REGISTERED_TOOL" \
  population Iron "$PLAN" "$SCHEMATIC" "$EVIDENCE_DIR" "$OUTPUT_PARENT/result"
TMPDIR="$PWD" tools/rng_finder/tests/legacy.sh bash -ec '
  cargo build --release --locked --manifest-path batch/Cargo.toml \
    --bin registered-population --bin validate-populated
  python3 -B tests/check_registered_population.py "$1" "$2"
' bash "$REGISTERED_TOOL" "$PACKAGE_ROOT"
```

On a host matching the profile, run
`registered-population TOOL EVIDENCE_DIR Iron|Gold PLAN` for inventory JSON.
Append the original schematic and a new result directory to publish the
annotated plan and blueprint together. When there are no replacement
positions the original schematic is retained. Otherwise the result is a
Litematic with independently switchable cleanup regions. The test replays
each capture using the public Python reference, compares plan and decoded
NBT, and checks collisions and changed artifacts.

A complete finite inventory covers the requested columns only. Incoming
influence and world history remain unknown. The report keeps
`cleanup_ready` and `rng_sync_proven` false. Neither worker edits a world.

### Registered terrain in the desktop

On Linux with the matching registered host dependencies, build both public
release binaries. Supply a separate registered tools/rng_finder directory
and an existing writable evidence directory outside its checkout.

```sh
cargo build --release --locked --manifest-path tools/rng_finder/Cargo.toml
cargo build --release --locked --manifest-path tools/rng_finder/desktop/Cargo.toml
tools/rng_finder/desktop/target/release/rng-finder-desktop \
  --registered-terrain "$REGISTERED_TOOL" "$EVIDENCE_DIR"
```

The Registered Terrain window uses the registered scanner for seed-only
Mob, Iron and Gold searches. Iron and Gold selection fingerprints include the
population profile. Mob fingerprints cover search settings, and exact
preparation repeats terrain checks. Iron and scheduled Gold can attach a finite inventory.
Exports check both file hashes and revalidate populated plans. Keep temporary
files and exports outside the registered checkout. Saved worlds, Fortune and
Witch searches retain their standard workers. Launch without the flag for
the standalone desktop.

For registered Slime excavation on a host matching the current profile,
build the public scanner and set `RNG_LEGACY_SLIME_ROOT` to the trusted
legacy package root described above. Keep both checkouts outside `/tmp`.
The worker invokes `/usr/bin/bwrap` with a read-only filesystem, private
temporary storage, no network and an empty PATH. Only the biome and
terrain scan runs with the legacy files. The desktop worker verifies the
current palette before creating the removal overlay. A failed check stops
preparation without retrying against another profile.

```sh
cargo build --release --locked --manifest-path tools/rng_finder/batch/Cargo.toml \
  --bin registered-generated
RNG_LEGACY_SLIME_ROOT="$LEGACY_ROOT" \
  tools/rng_finder/desktop/target/release/rng-finder-desktop \
  --registered-terrain "$REGISTERED_TOOL" "$EVIDENCE_DIR"
```

To check file identities without starting a JVM or generating terrain,
use the same runtime environment as the desktop session and run

```sh
RNG_LEGACY_SLIME_ROOT="$LEGACY_ROOT" \
  tools/rng_finder/desktop/target/release/rng-finder-desktop \
  --preflight-registered-terrain "$REGISTERED_TOOL" "$EVIDENCE_DIR"
```

The JSON report checks the local release calculator, ordinary terrain,
legacy Slime eligibility, native palette and dynamic population separately.
A missing prerequisite returns a nonzero exit code. The Slime check runs
the public scanner in verification mode when the legacy root is set.
A successful identity check does not guarantee that a candidate fits the
render budget or that generation can complete within the resource limits.

To replay the historical desktop comparisons with the trusted package root
described above, run the following from the repository root. The test uses
a read-only sandbox and an empty worker PATH.

```sh
TMPDIR="$PWD" tools/rng_finder/tests/legacy.sh bash -ec '
  cargo build --release --locked
  cargo build --release --locked --manifest-path desktop/Cargo.toml
  python3 -B tests/check_registered_terrain_desktop.py "$1" "$2"
  python3 -B tests/check_registered_terrain_desktop.py "$1" "$2" --mob
  python3 -B tests/check_registered_terrain_desktop.py "$1" "$2" --slime-root "$3"
  python3 -B tests/check_registered_terrain_desktop.py "$1" "$2" --preflight-root "$3"
' bash "$REGISTERED_TOOL" "$PACKAGE_ROOT" "$LEGACY_ROOT"
```

The fourth command checks that a missing legacy root affects only Slime.
The second command compares a Witch-target Mob batch with standalone MCP,
including all row events, selected output, exact preparation and decoded NBT.
The third command tests two Slime cases. A partial component at Y=15 omits
the controller and exercises the registered scan, current palette, overlay
and desktop export. The check compares all 28 markers, decoded NBT, plan
and exported hashes. This fixture cannot establish full farm feasibility.

For the complete underground candidate, the test interrupts a live JVM
and reruns the same selection. Its 38,798 markers occupy 93 distinct
64×64 zones before any build regions are counted. The client limit is 32
regions. Both implementations must reject this candidate with the same
error, and no selected files may remain.

### Offline population inspection

From `tools/rng_finder`, build the read-only inspector with
`cargo build --locked --manifest-path batch/Cargo.toml --bin inspect-snapshot`.
It reads one JSON request from standard input. For example, to inspect a
captured column up to Y=63 and exclude a protected build, run

```sh
echo '{"format":"reference","path":"snapshot.bin","targets":[[-1,64,0]],"corner":[-8,32,4],"dimensions":[4,4,4]}' |
  batch/target/debug/inspect-snapshot
```

Targets use chunk X, exclusive height, and chunk Z. Use `"format":"farm"`
for final-only v1 or v2 captures. Set `"require_closed":true` to reject
missing fluid faces. Use `max_cells` to limit connected fluid traversal.

For an offline cleanup preview, use `"format":"preview"` with a raw V1
snapshot `path`, `targets`, a `schematic` path (64 MiB maximum), and fresh
`plan` text containing the build anchor. Supply a fixture `binding` object
and a `fingerprint` beginning with `fixture-`. The inspector returns the
annotated `plan`, Base64 `artifact` and `receipt_verified: false` on stdout.
See the historical `tests/check_rust_populated_plan.py` fixture for a complete request.

To compare two P01 directories, send
`{"format":"compare","reference":"before","candidate":"after"}`.
Each directory must contain `snapshot.bin`, `trace.bin`, and `side-effects.bin`.
The inspector checks changed cells against native writes and reports excluded
entity UUID fields. Set `format` to `compact` for typed storage with the
frozen table digest. For a V2 receipt, use `receipt` with `path` and the
inspection fields above, or `compare-receipt` with the receipt as `reference`
and a compact capture directory as `candidate`. Both require `sha256` and
check the receipt bytes, decoder hashes and source file metadata.

Use `wrapped-receipt` to inspect a producer wrapper. Supply its `path`,
trusted `sha256`, expected `producer` object and the same projection fields.
The Rust loader checks the producer role, the disabled cache key, the
wrapped V2 payload and the decoder and input identities. The payload path
must be absolute. Unsupported encodings fail closed, including non-UTF-8
Unix paths represented by lone surrogate escapes.

For `registered-reference`, set `path` to the registered tool directory,
supply a signed integer `seed` and use the same projection fields. The
pinned locator and seal select the producer, wrapper and decoder files.
The seed must match and the request must contain 1 to 64 distinct final
columns in the reference. The inspector reads files in place and executes
no code from the registered installation.

For a dynamic capture use `format` equal to `dynamic`, the native output
directory as `path`, a signed integer `seed`, `targets` and the captured
`profile` object. The inspector reconstructs the requested chunk domain
and checks loaded columns, coverage counters, entity exclusions and fluid
frontier membership against it. This diagnostic never starts a JVM.

On Linux, `{"format":"replay-dynamic","path":"attempt/request"}` reads a
recorded `request.json` and its adjacent `native/` output. The inspector
rebuilds the request, checks the capture and returns the full inventory
on stdout. This includes the producer profile and block positions. Keep
the output private. Replay never starts Java, populates a runtime cache or
authorizes a live profile.

For a differential replay against the current release inspector, run
from `tools/rng_finder`.

```sh
cargo build --release --locked --manifest-path batch/Cargo.toml --bin inspect-snapshot
RNG_TEST_SNAPSHOT="$PWD/batch/target/release/inspect-snapshot" \
  tests/legacy.sh python3 -B tests/check_dynamic_replay.py "$RECORDED_RUNS"
```

The test walks recorded captures sequentially. It compares full canonical
inventory hashes and prints only summary information. Use `--limit N` to
check the first N snapshots.

For a cleanup plan replay, use `format` equal to `replay-plan` with the
same request directory, `mode` equal to `Iron` or `Gold`, a fresh `plan`
string and a `schematic` path. Rust compares the plan's seed and full
ticking footprint with the recorded request. It restores tick order before
collecting cleanup records. It returns an annotated plan and Base64
artifact with a fixture fingerprint. The preview cannot authorize an
export. This mode may call the local Java palette converter.

To compare plans and decoded Litematic data with Python, use the release
inspector with a local JDK and MCP runtime.

```sh
RNG_TEST_SNAPSHOT="$PWD/batch/target/release/inspect-snapshot" \
  tests/legacy.sh python3 -B tests/check_dynamic_plan.py "$RECORDED_RUNS"
```

The harness builds synthetic plans from the captured columns. It uses a
matching half-block player position for Iron and places Gold's partial
column last. These fixtures exercise rendering without reconstructing
the original player's position or the original order of full-height ticks.
A coverage failure marker prevents rendering even if snapshot files exist.

On Linux, use `dynamic-binding` with the report's `binding`, requested
`targets` and either a synthetic `profile` or the registered tool directory
as `path`. Rust reconstructs the request and checks the producer fields,
ordered columns, request key, load bounds and fluid frontier records.
A successful `coverage_valid` result checks consistency only. The binding
contains a loaded count. Checking actual frontier membership requires the
raw capture. This diagnostic does not run the native producer or verify
all runtime dependencies.

A caller-supplied digest cannot establish producer approval. All diagnostic
responses retain `receipt_verified: false`. No command writes a schematic or
edits a world. Registered generation still requires its original validators.

To replay the historical differential checks, build the pinned inspector
inside the runner. The compact fixture uses a test-only table and checks
that production validation rejects it.

```sh
tests/legacy.sh bash -ec '
  cargo build --locked --manifest-path batch/Cargo.toml --bin inspect-snapshot
  python3 -B tests/check_rust_snapshot.py
  python3 -B tests/check_rust_population.py
  python3 -B tests/check_rust_receipt.py
  python3 -B tests/check_rust_populated_plan.py
  python3 -B tests/check_rust_compact.py
  python3 -B tests/check_rust_dynamic.py
  python3 -B tests/check_dynamic_binding.py
'
```

For a read-only check of an existing populated export, build both tools and
pass the directory containing the plan and one combined artifact.

```sh
cargo build --locked --manifest-path batch/Cargo.toml --bin inspect-snapshot --bin validate-populated
batch/target/debug/validate-populated "$REGISTERED_TOOL_DIR" "$ARTIFACT_DIR"
```

The validator streams the artifact through SHA-256. It checks the report
against the active profile, producer seed, ordered ticking footprint,
placement corner, cleanup instructions and checklist. It requires a populated
report. A successful check establishes consistency with the registered
inputs. It does not authenticate a plan supplied by a third party or prove
that cleanup is safe. The command does not write files or launch Python.

For a read-only comparison with an installed static capture, build the
current inspector with the preceding Cargo command and run this from the
development tool directory.

```sh
RNG_TEST_SNAPSHOT="$PWD/batch/target/debug/inspect-snapshot" \
  tests/legacy.sh python3 -B tests/check_registered_reference.py "$REGISTERED_TOOL_DIR"
```

The harness compares Rust against
the independent Python snapshot decoder at three heights. It checks that
the wrong seed, duplicate columns, an invalid height and an uncovered
column all fail. It also creates a temporary static-only fixture using
links to the registered decoder files. Rust validates a Python-rendered
Gold plan with an empty height range and rejects a changed seed, portal
height or artifact. This test does not exercise a dynamic producer.

To compare static preparation and desktop export with the current Rust
drivers, run

```sh
cargo build --locked --manifest-path batch/Cargo.toml --example static-prepare-check
cargo build --locked --manifest-path desktop/Cargo.toml --example static-export-check
RNG_TEST_SNAPSHOT="$PWD/batch/target/debug/inspect-snapshot" \
  tests/legacy.sh python3 -B tests/check_registered_reference.py "$REGISTERED_TOOL_DIR" \
  --prepare-worker "$PWD/batch/target/debug/examples/static-prepare-check" \
  --export-worker "$PWD/desktop/target/debug/examples/static-export-check"
```

The drivers use a temporary static-only profile and disposable output folders.
The harness checks Iron over one full column and Gold at exclusive heights
0 and 96. Preparation may require the local JDK and MCP palette. Export
uses an empty executable search path. The production desktop takes its tool directory from the build.

For an installed Linux dynamic profile, use the current debug inspector
to compare independent profile selection and a synthetic request.

```sh
RNG_TEST_SNAPSHOT="$PWD/batch/target/debug/inspect-snapshot" \
  tests/legacy.sh python3 -B tests/check_registered_dynamic.py "$REGISTERED_TOOL_DIR"
```

### Linux process and memory checks

From `tools/rng_finder`, run the following checks with local MCP jars and a JDK.

```sh
cargo run --locked --manifest-path batch/Cargo.toml --bin native-memory -- 0
cargo test --locked --manifest-path java_runtime/Cargo.toml
cargo test --locked --manifest-path terrain/Cargo.toml --lib guarded_inventory -- --ignored
```

The memory probe takes competing admission bytes. It checks host availability
and all visible cgroup-v2 ancestor limits against a strict 2.5 GiB margin.
Exit status 1 means insufficient headroom or a failed measurement. A successful
sample reserves no memory.

The terrain test compares both Rust process guard versions against the same
standalone Java inventory. It uses disposable directories. V2 records resource
usage and termination decisions in its attempt ledger. The opt-in
[registered terrain session](#registered-terrain-in-the-desktop) uses Rust to
check the registered inputs and validate the resulting artifacts. A profile
that pins Python files still requires those exact files as identity evidence.

### Ordinary desktop exports

The desktop launches its own executable with `--export-worker` for ordinary
Mob, Fortune, Iron and Gold file pairs. No separate worker build is required.
Populated cleanup and Witch snapshots always use their specialized validators.
The worker checks the original hashes for conventional candidates.
The embedded worker rejects a required populated report if its marker is
missing or its binding is stale. For a sealed static reference alone, Rust
reconstructs the inventory from the snapshot and checks the projected
records before and after copying. A dynamic, farm, context, generated or
checkout-wide registration still requires its dedicated runtime validator.
The standalone export helper rejects
populated reports. The worker tests exercise rollback after a simulated
post-copy identity change.

To run the current Rust worker tests and compare the current debug desktop
with the historical export fixtures, run

```sh
cargo test --locked --manifest-path tools/rng_finder/worker/Cargo.toml
cargo build --locked --manifest-path tools/rng_finder/desktop/Cargo.toml
RNG_TEST_DESKTOP="$PWD/tools/rng_finder/desktop/target/debug/rng-finder-desktop" \
  tools/rng_finder/tests/legacy.sh python3 -B tests/check_export_worker.py
```

`RNG_EXPORT_WORKER` optionally selects an absolute path to a standalone
worker for development. Unset it to use the embedded worker.

The export comparison contains version 1 synthetic fixtures for standalone commit `4e4dc7d`.
It runs one fresh worker per request in a disposable directory. Relative paths
keep temporary roots out of expected events. The tests compare successful
events, bytes, missing-input errors and cancellation exactly. OS error text
varies for collisions and failed writes, so those cases check error status
and all remaining files. Elapsed time and peak RSS are diagnostic only.

The Rust executable accepts a single JSON line with `action` set to `export`,
`source`, `destination`, and an additional `expected_sha256` object mapping
both filenames to lowercase SHA-256 digests. The search worker hashes the
original bytes at preparation. The desktop retains the digests with the
selected candidate and rechecks export eligibility after folder selection.
Missing hashes or a failed Rust export stop the request.

The first local comparison had zero fixture mismatches. Sample fresh-process
times for the tiny litematic and schematic pairs were 81.60 and 79.31 ms
for Python and 2.68 and 3.04 ms for debug Rust. Both reported 22,772 KiB
peak RSS via Linux wait4, which includes the forked test runner before exec.
These samples do not measure isolated worker memory or full search performance.
The 64 MiB cancellation case sends SIGTERM after the first output appears.
Rollback covers handled errors and cooperative cancellation. A hard kill or
power loss can leave partial files.

See [validation results](../../docs/VALIDATION.md) for search, world and registered worker checks.
