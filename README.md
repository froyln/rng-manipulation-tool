# Minecraft 1.12.2 RNG manipulation tool

A Rust candidate calculator and Iced desktop interface for Minecraft Java **1.12.2** world-RNG manipulation. The Gold tab exports a complete Pigman RNG machine with an autosave detector, one start lever, sliced portals, stepped packed-ice/water spawn floors and an optional saved-world cleanup overlay.

The current Pigman template omits accidentally captured trees/plants and the obsolete button-delay branch. With a saved Overworld selected, the export is **one `.litematic`** containing the machine and actual nonflammable red-concrete replacement blocks, split into compact subregions. These are exact replacement positions, not borders. Other modes include hostile-mob, Fortune and iron-golem candidate calculations; they have different verification limits.

## Requirements

- Rust/Cargo to build the calculator.
- Python 3.11 or later is optional for differential tests, rollback and separately registered runtime profiles. The standalone Rust build and desktop do not require a Python interpreter.
- Linux desktop with a file-dialog portal or Zenity fallback for the Rust UI; other platforms are not yet verified.
- A JDK (`java` and `javac`) and a locally prepared **MCP stable-39, Minecraft 1.12.2 deobfuscated runtime** with its dependencies for desktop terrain scanning and native palette conversion. Java 8 was used for gameplay tests. Minecraft binaries and decompiled game code are not included.

The command-line calculator and connected schematic exports run in Rust without Python or the Minecraft runtime. Mob, Fortune, Iron and Gold desktop searches require the Java MCP runtime, including when a saved world is selected. The Witch calculators take explicit inputs and have separate requirements below.

## Standalone source archive

From a full Linux checkout, run `tools/rng_finder/package-standalone.sh > rng-finder.tar.gz`.
Extract with `tar -xzf rng-finder.tar.gz` in an empty directory and enter
`rng-finder`. Build there. If you move the tree, rebuild the executables
and local engine registrations. The archive includes Rust sources, Java
helpers, public examples, build references and attribution. Python rollback
scripts, differential tests and externally registered profiles are available
only in their respective development checkouts.

## Build and launch

From the repository root:

```sh
cargo build --release --locked --manifest-path tools/rng_finder/Cargo.toml
cargo run --locked --manifest-path tools/rng_finder/witch/Cargo.toml --bin build-engines
cargo run --release --locked --manifest-path tools/rng_finder/desktop/Cargo.toml
```

After building, run `tools/rng_finder/launch-local.sh --preflight` for a JSON readiness report. It probes Java terrain and block conversion without opening a save. Check the StrictMath details before using a Witch calculation that needs a pinned Java build. Run `tools/rng_finder/launch-local.sh` to reopen the desktop without rebuilding.

The Rust desktop has six tabs. Mob, Fortune, Iron and Gold share world and server inputs. Each mode keeps its own settings. Mob ranks terrain-accepted candidates by conditional output and AFK distance. Wait for the batch to finish before treating the first row as the final recommendation. Check rejected rows for clearance problems. Use the plan's player coordinates when they differ from a marker or start platform.

Use Ctrl+Enter to search, Escape to cancel and Ctrl+S to export. Tab/Shift+Tab moves focus; Enter/Space activates buttons and Left/Right changes focused tabs or choices. Review coordinates, build requirements and the complete plan before export. Existing files are never overwritten. [Earlier interface preview and verification](docs/interface/IMPLEMENTATION.md).

The desktop runs searches, saved-world inspection, schematic assembly, Witch calculators and exports in Rust worker processes. Java supplies Minecraft terrain, native block properties and pinned StrictMath results. Separately registered generated or populated runtime profiles stay on their existing validators. Default binaries exclude Python dispatch. Development checkouts can enable [reference builds for differential testing](tools/rng_finder/README.md#reference-builds-for-differential-testing). The former Tkinter interface has been removed. Select a saved world through the Rust desktop.

Configure the deobfuscated runtime before searching in the desktop. By default the scanner looks under `$GRADLE_USER_HOME/caches` (or `~/.gradle/caches`) for:

```text
minecraft/net/minecraft/minecraft/1.12.2/stable/39/minecraftBin-1.12.2.jar
modules-2/files-2.1/**/*.jar
```

This is the existing MCP/ForgeGradle cache layout, **not an ordinary vanilla server jar**. If your legally obtained local development runtime is elsewhere, provide its full Java classpath, including dependencies:

```sh
export RNG_MINECRAFT_CLASSPATH='/path/to/minecraftBin-1.12.2.jar:/path/to/dependency.jar'
cargo run --release --locked --manifest-path tools/rng_finder/desktop/Cargo.toml
```

Use `;` instead of `:` between classpath entries on Windows. This repository does not download or set up MCP for you. A missing runtime causes an explicit setup error.

For the standalone interactive calculator:

```sh
cargo run --release --manifest-path tools/rng_finder/Cargo.toml
```

### Read a saved seed from the CLI

Set `SAVE` to a Java 1.12.2 save directory containing `level.dat` and `region/`.
The reader prints the signed decimal seed and exits with an error if inspection fails.
It leaves the save untouched. The following Fortune search uses only the seed.
Use the desktop for terrain inspection and cleanup.

```sh
seed=$(tools/rng_finder/target/release/rng-finder --world-seed "$SAVE") || exit 1
tools/rng_finder/target/release/rng-finder --fortune "$seed" diamond 3 4 0 0 25 0 10 out
```

## Witch calculators

Run `cargo run --locked --manifest-path tools/rng_finder/witch/Cargo.toml --bin build-engines` after changing calculator sources, examples or toolchains. This builds the four local Rust examples and records file hashes under `tools/rng_finder/target/`. The desktop rechecks these before export. A local build identifies what ran. It does not certify gameplay results.

* **Quad Witch** can enumerate reset and advance schedules. For declared world or global RNG draws, choose Arithmetic request and use `examples/arithmetic.json` under the tool directory. The example reproduces Java Random's first signed integer for seed zero. Enter the internal state for each draw. Laboratory evidence replay, entity initialization and chunk proposals are unavailable in this standalone arithmetic profile.
* **Perimeter request** and **Perimeter search** take `examples/example-request.json` and `examples/example-positive-search.json` respectively. These describe synthetic geometry. A missing input can make a path unavailable. Compare each candidate's status before using the ranking.
* **Advanced Witch RNG** compares finite declared scenarios. See `examples/advanced-witch.json`. Gaussian paths depend on exact JDK files. The positive perimeter example and Advanced calculations use the OpenJDK 8u514 files listed in `examples/strict-runtime.json`. Historical perimeter requests keep their separate JDK check.

To use a trusted JDK outside the default system path, set
`RNG_PINNED_JDK8U514_HOME` for the 8u514 profile or `RNG_PINNED_JDK8_HOME`
for the legacy profile. Both require absolute, resolved installation paths
and retain the original file checks. See [JDK verification](tools/rng_finder/README.md#locate-pinned-jdk-8-installations).

These calculations do not measure sustained farm output. No world, live capture or private runtime installation is included.

## Terrain and cleanup limits

The standalone scanner uses MCP base generation with structures enabled. It prefers the Minecraft 1.12.2 dependency versions in a shared Gradle cache. Use an explicit classpath if the cache mixes incompatible versions. The plan records the local runtime digest for cleanup. Seed predictions cannot establish the contents or tick order of an inhabited world. Populated reference data is unavailable without a separate matching registration. Check actual blocks before editing.

## Verification

Build the local engines before running the desktop tests. The Rust test
commands work in the source archive. Python checks require the development
checkout. See [standalone package verification](tools/rng_finder/README.md#standalone-verification)
for the clean build, virtual display and process tracing checks.

```sh
cargo test --locked --manifest-path tools/rng_finder/Cargo.toml
cargo test --locked --manifest-path tools/rng_finder/desktop/Cargo.toml -- --test-threads=1
for crate in worker java_runtime terrain litematic world batch witch; do
  cargo test --locked --manifest-path "tools/rng_finder/$crate/Cargo.toml" || exit 1
done
python3 tools/rng_finder/tests/check_rust_world.py
python3 tools/rng_finder/tests/check_cli_cancel.py
python3 tools/rng_finder/tests/check_rust_witch.py
python3 tools/rng_finder/tests/check_desktop_worker.py
python3 tools/rng_finder/tests/check_rust_assembly.py
python3 tools/rng_finder/tests/test_quad_schedule.py
python3 tools/rng_finder/tests/check_autosave_schematic.py
python3 tools/rng_finder/tests/check_combined_schematic.py
```

With the configured MCP runtime:

```sh
cargo build --release --locked --manifest-path tools/rng_finder/batch/Cargo.toml
python3 tools/rng_finder/tests/check_rust_batch.py
python3 tools/rng_finder/tests/check_rust_inventory.py
python3 tools/rng_finder/tests/check_terrain_scan.py
python3 tools/rng_finder/tests/check_candidate_batch.py
python3 tools/rng_finder/tests/check_bullet_export.py
python3 tools/rng_finder/tests/check_portal_tick_model.py
python3 tools/rng_finder/tests/check_portal_successes.py
python3 tools/rng_finder/tests/check_portal_water.py
python3 tools/rng_finder/tests/check_shared_detector.py
python3 tools/rng_finder/tests/check_mob_roof.py
python3 tools/rng_finder/tests/check_combined_litematic.py
python3 tools/rng_finder/tests/check_rng_cleanup.py
```

Build the release binary before Python checks. Additional focused checks are in `tools/rng_finder/tests/`. These are script-based checks, not all discoverable by unittest. See [validation limits](docs/VALIDATION.md) and [source attribution](THIRD_PARTY.md).

Portal CLI searches accept `--portal-successes 1`, `2` or `3` (default1), for example:

```sh
tools/rng_finder/target/release/rng-finder --portal 84785424703645 3 0 0 0 0 10 output --portal-tick-model --portal-successes 3
```

That constructed reference seed matches3/3at region0,0; it is not a recommendation to use someone else's world seed/coordinates. The search accounts for successful-spawn yaw and baby/jockey World.rand calls before later checks. See [multi-check model and limits](docs/MULTIPLE_TICKS.md). An aligned three-spawn tick is not a guaranteed3xhourly farm yield.

The default sliced Pigman template transports mobs toward+Z over packed ice, through open fence gates and into a dry receiving channel outside the portal chunk. Leave the outlet gates open and empty/connect the receiving channel to your own collection system. When upgrading an old flat-floor build, remove the old last floor row identified in the new plan before a non-air paste. Always use the new plan's placement origin: the lower receiving floor changes the schematic origin while portal/grid/AFK world coordinates stay fixed. Legacy trace-mode frames retain their old layout.

## Hopper grid and Mob roof

Mob, Fortune and Iron use Slowik’s combined hopper grid. Regenerate the complete build and follow the new minimum corner. Remove obsolete circuitry before a non-air paste. Test the schematic on a disposable copy first. Preserve inventories and avoid neighbor updates during placement.

For Fortune and Iron, switch the original lever on from the white platform and allow two natural autosaves. For Mob, switch it on at the start platform, return to the separate AFK point and allow three natural autosaves. Leave the lever on. Supply your own access route. Gold keeps its separate scheduled and manual layouts.

Slime calculations cover underground slime chunks below Y40. The scanner rejects unsupported biome spawn lists. Entity RNG still controls the spawn gate and size.

Mob candidates include a non-spawnable opaque bottom-stone-slab roof with a 15-block overhang, a three-block interior and species clearance. Search rejects incompatible height bounds or circuit conflicts. Clear the listed interior/floor volumes before non-air placement, and spawn-proof terrain below the roof shadow. The sampled-column control remains above the roof. [Evidence and limits](docs/VALIDATION.md).
