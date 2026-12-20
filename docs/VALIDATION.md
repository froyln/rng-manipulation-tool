# Validation and limits

The arithmetic follows Minecraft Java1.12.2 world RNG: a mansion-region reseed, four bounded nextInt(60) calls, player light-check draws, then the modeled tick order and portal rolls. This is not population RNG, entity RNG or updateLCG prediction. Portal coverage avoids needing to predict updateLCG-selected positions. Chunk-list history and additional World.rand consumers still matter.

Prepared vanilla1.12.2 worlds tested one Survival-mode lever interaction followed by natural autosave cycles. The trimmed export produced1181new pigman UUIDs in101.82seconds, with shared-input waves at2.792,36.045,81.050seconds. Earlier full connected exports produced2143and2141 in approximately161seconds versus14 in a no-input control. These are prepared worlds and short observation windows, not resource-acquired survival construction or hourly gold yields.

Actual-terrain copies of a user's world produced696new pigmen/~82seconds vanilla and666/~83seconds with Kisde-Carpet after cleanup. An unchanged vanilla copy also boosted671/~82seconds after controlled AFK warmup/rejoin/start: leftover lava was therefore not established as the sole cause of the earlier live failure. The user subsequently reported that their live farm worked. That report is distinct from independently recorded rate tests. The trimmed version was retested in vanilla, not a new Kisde gameplay run.

Recorded test environment: official vanilla server SHA256fe1f9274e6dad9191bf6e6e8e36ee6ebc737f373603df0946aafcded0d53167e, OpenJDK1.8.0_512-b09, AMD Ryzen52600/x86_64,256–768MBheap, Overworld, one Survival protocol player, view10, Hard, clear, normal20TPS, randomTickSpeed3/doMobSpawningtrue. No behavior-changing rules in vanilla tests. The Minecraft runtime used by pinned Java checks is MCP stable39. Other versions, fork behavior, view distances, collection/killing and long-duration reliability require separate verification.

The main research workspace retains raw private test logs and world-specific artifacts; they are deliberately excluded from this standalone distribution. Tests shipped here check arithmetic, exact blockstates/voxel positions, NBT encoding, region bounds, wiring and exports. Full in-game rendering is not established by a parser/unit check.

The Gold selector now searches for at least1/3(default),2/3or3/3 passing checks per aligned tick, including successful-spawn World.rand calls. Real pinned portal/spawn methods confirm known two/three-success reference sequences and513initializations. Revised prepared exports produced2365new pigmen/100.888s(two-check target) and3114/100.876s(three-check target), each one Survival interaction followed by automatic cycles. One short run per mode passed; different reset seeds and phase windows do not establish exact2x/3xrate multipliers. No revised Kisde/live-world reproduction is claimed.

The stepped packed-ice/water transport is described in [water transport](WATER_TRANSPORT.md), including its prepared-world movement test and retrofit requirements.

## Shared detector, roof and Rust desktop follow-up

The existing Command detector is shared across modes while preserving each loading lattice. Eleven selected prepared vanilla 1.12.2 view-10 trials record repeated input cycles. Mob matched 1902/1902 sampled spawner-entry states. Iron matched 2623/2625 pre-village states and produced 2546/2542 new golems at the predicted block in paired receiver-equipped trials; it requires a linked Nether receiver. Transition mismatches and failed shaded/no-receiver fixtures were retained privately. Fortune harvesting remains unverified; Gold manual/exact trials had zero exact selected-state matches, so their automatic outcomes are not calibrated.

Eight prepared Mob roof trials include actual first-position matches for all six species, saved daylight/light-zero and height-bound checks. Witch sampler states matched 1708/1710, with two transition mismatches retained. A no-input control was comparable to intervention; this does not establish a production boost. Bottom slabs are opaque and reject roof-top spawning in native method probes. Survival construction, other view distances and long-term yields remain open.

The original Rust frontend used a headless Python backend. The standalone desktop now runs embedded Rust workers. See [standalone worker verification](../tools/rng_finder/README.md#standalone-verification). The following results describe the original migration. Release build, 19 RNG tests, four desktop tests, six worker checks and 12 affected regression scripts passed in the research workspace. All four modes completed actual terrain-scanned searches; a native-dialog Gold export matched the independent headless result’s full block/entity NBT. UI validation does not establish new gameplay evidence. See [desktop migration checks and limitations](interface/IMPLEMENTATION.md).

## Offline population parity

The [Rust inspector](../tools/rng_finder/README.md#offline-population-inspection)
uses synthetic P01 captures to check snapshots, connected fluid boundaries,
protected build exclusions, ordered callbacks, side effects and V2 receipts.
The compact storage test compares the physical file hashes, decoded arrays,
canonical trace and excluded UUID fields against Python. Its disposable table
is accepted only by the test harness. The same fixture must fail production
table validation.

The Rust reader also checks a producer-bound receipt independently of the
dynamic runtime. A read-only replay of the registered static capture matched
the Python raw snapshot decoder for every recorded final column at exclusive
heights 0, 64 and 256. Both readers agreed on materials, tick records,
connected fluids, projected positions, instructions and checklist. The Rust
inspector rejected an incorrect seed, repeated columns, height 257 and a
column outside the capture. No registered code ran. No capture data ships
with the standalone application.

The dynamic output suite uses synthetic provider data and replaces the
native launch in its Python oracle. It exercises coverage and frontier
checks independently of the process guard. A separate Linux test runs
the standalone Java scanner under both Rust guards and compares its
binary inventory against an unguarded scanner session.

These tests do not establish a registered runtime identity, prove RNG
synchronization or authorize editing a world. The registered execution path
still requires its original validator and approved artifacts.

## Standalone runtime checks

The [Rust preflight](../tools/rng_finder/README.md#runtime-checks) checks
calculator freshness and Witch registrations, reads one generated terrain
column and resolves three legacy block states. These probes establish local
software readiness only. They cannot certify a saved world, validate a
population receipt or predict in-game outcomes. The separate registered audit
checks files without running the registered software.

### Release worker comparison

Linux samples used fresh worker processes with OS caches intact. Six direct
searches ran twice per implementation. All 12 comparisons matched on events
after excluding file hashes, decoded schematic data and plan bytes. Each
worker's own file hashes were verified. Export and arithmetic matched on
events and file bytes. No case was skipped.

The historical `tests/check_rust_search.py` fixtures use
view 10 and radius 0 except the second Fortune case, which uses radius 1
and skips the initial candidate. Both Fortune runs use seed 12345, center
(0, −1280), diamond, level 3, target 4 and zero advances.

| Fixture | Python first / repeat (ms) | Rust first / repeat (ms) | Python peak RSS (KiB) | Rust peak RSS (KiB) |
| --- | ---: | ---: | ---: | ---: |
| Saved-world seed | 61.33 / 73.90 | 3.60 / 3.39 | 26988 | 26868 |
| Ordinary export | 61.22 / 68.80 | 3.21 / 3.39 | 26960 | 26888 |
| Explicit arithmetic | 93.59 / 76.61 | 13.78 / 13.11 | 27020 | 26752 |
| Quad schedule | 84.22 / 89.24 | 12.62 / 12.99 | 26872 | 26840 |
| Quad scene | 83.11 / 86.53 | 20.18 / 18.48 | 27388 | 27576 |
| Quad perimeter | 568.33 / 558.67 | 344.56 / 329.43 | 50224 | 57504 |
| Quad perimeter search | 1995.16 / 2022.00 | 1601.90 / 1587.18 | 72000 | 92148 |
| Advanced declared | 636.51 / 628.34 | 345.54 / 345.54 | 28248 | 26972 |
| Advanced laboratory | 1141.28 / 1137.29 | 1014.08 / 1023.34 | 70244 | 67656 |
| Gold exact | 9395 / 9579 | 6416 / 9813 | 421304 | 389404 |
| Fortune | 19487 / 22904 | 10967 / 13091 | 367352 | 405664 |
| Fortune with skip | 14342 / 10747 | 7419 / 7039 | 368044 | 396844 |
| Iron | 10649 / 11018 | 6850 / 10801 | 365404 | 438032 |
| Mob | 7068 / 10963 | 6517 / 11410 | 368748 | 382288 |
| Gold scheduled | 10752 / 9322 | 6723 / 6847 | 362124 | 376876 |

Peak RSS is the maximum of two Linux wait4 readings. Each search measurement
starts its own small parent process to isolate earlier NBT decoding. The
Rust Iron peak was 72628 KiB higher. Concurrent builds overlapped parts of
the suite. These timings are observations on one host.
See [measurement commands](../tools/rng_finder/README.md#worker-measurements).

The Mob and exact Gold repeats took longer in Rust during this run.
A follow-up without concurrent builds matched both outputs again. Mob took
6.37 / 6.73 seconds in Python and 6.43 / 6.30 seconds in Rust. Exact Gold
took 9.70 / 10.50 seconds in Python and 6.70 / 6.89 seconds in Rust. The
sample size is too small to establish a consistent Mob speed difference.

The first nine rows come from a separate two-sample worker run with a
fresh measurement parent for each sample. All 36 invocations passed with
zero mismatches and zero skips. Saved-world checks verified the resolved
path and unchanged save before removing the temporary path for comparison.
Advanced checks verified each report and result against its snapshot and
compared the progress, trajectories, summaries and registration identities
after excluding machine and resource measurements. Other worker cases
matched on events and file bytes.

The initial Rust Quad perimeter search peaked at 104944 KiB. Moving the
winning trajectory and candidate rows into the report avoided two copies
and reduced the observed peak to 92148 KiB in the table above.

A further change stores each candidate's events in sorted JSON as they
arrive and expands only the winning trajectory. Repeating the same nine
fixtures yielded zero mismatches and zero skips across 36 invocations.
Quad perimeter search took 1537.53 / 1566.94 ms in Rust and 2017.88 /
2033.95 ms in Python. Peak RSS was 72864 KiB in Rust and 72080 KiB
in Python. The Rust peak fell 20.9% from the previous run. This small
sample does not establish a general memory bound.

The Witch parity test recomputes the winning event digest with Python
and checks selection against completed candidate rows. A separate run
reversed the height order. Both implementations selected height 17 with
four modeled insertions over height 16 with zero and exported identical
files. These counts describe a synthetic scene.

### Independent assembly comparison

A separate run used the original Python assembler for the reference worker
and native assembly for the release desktop. All seven direct search tests
and six batch tests passed without skips. They covered six direct searches,
input errors, cancellation and 29 batch rows across Mob, Fortune, Iron and
exact Gold. Both implementations agreed on selection, re-preparation,
plans and decoded NBT. The calculators share Rust enumeration. The comparison
isolates assembly and worker differences, so it cannot independently prove
the enumeration algorithm.

### Clean source archive

The five CLI assembly cases ran with an empty PATH. Linux process tracing
observed a single executable per case and no child launches. The checks
covered 23 placement plans across Mob, Fortune, Iron, scheduled Gold and
exact Gold. The differential assembly test also compared all decoded tags,
component files and plans, then retried after a late output collision.

The offline release build registered both shared dependencies. The test
modified `java_runtime/src/lib.rs` and `world/src/lib.rs` separately inside
the extracted package. Each change caused arithmetic to fail without
creating an output directory. Restoring the source bytes and retrying
reproduced the result JSON, text report and snapshot byte for byte.

A disposable package with a synthetic runtime binding rejected engine
setup and standalone arithmetic. The three existing registration files
retained their original hashes. Preflight reported the affected routes
as unavailable. This test did not modify a registered installation.

The archive build used an isolated tool PATH without Python. Xvfb showed
the Iced window, then sent a normal close request. The session directory
was removed. A separate tracing harness launched the extracted desktop
with only Java and javac on its PATH. On Linux the observed child processes
for the public fixtures were as follows.

| Request | Executions beyond the desktop worker |
| --- | --- |
| Saved-world seed, schedule and each snapshot export | None |
| Fortune search, first use | Calculator, javac and Java |
| Explicit arithmetic | One arithmetic calculator |
| Explicit scene or perimeter | One Quad pass calculator |
| Perimeter search | Two Quad pass calculators, javac and four Java calls |
| Advanced Witch | 32 Advanced pass calculations |

Cancellation at Java startup left no traced descendants. The retry used
the same output location and reproduced the original result and hashes.
These are fixture-specific counts. They do not imply every calculation
requires the same number of processes.

### Rust population cleanup preview

The historical cleanup preview suite runs the pinned debug inspector.
[Offline population inspection](../tools/rng_finder/README.md#offline-population-inspection).
Four fixture tests cover
negative coordinates, connected fluids, protected cells, an empty height
range, invalid requests and reuse of annotated plans. The comparison checks
decoded Litematic NBT and verifies each artifact digest before normalizing
that digest in the plan text. Rust unit tests also reject stale hashes,
altered report claims, duplicate markers and duplicate JSON keys.

The Rust library exposes `finite_inventory::Session::prepare` for Iron and
scheduled Gold. The registered terrain session validates generation in Rust.
A fixture preview cannot authorize an export.


### Static population preparation and exports

The Rust preparation driver matched Python on one full-height Iron column
and Gold prefixes at heights 0 and 96. The harness checks decoded NBT and
each file digest before comparing plan text with the digest normalized.
It also tests a mismatched seed and a conflicting dynamic registration.
These comparisons start from fixture schematics and a sealed snapshot.
They do not exercise live generation or the full registered desktop.

The desktop export worker replayed two Python-rendered Gold fixtures from
a sealed static snapshot. The fixtures used exclusive heights 0 and 96.
The worker preserved both output files byte-for-byte with an empty PATH.
It rejected existing destinations, changed seeds, altered material counts
with fresh file hashes, incorrect artifact hashes and an added dynamic
registration. The test used a temporary static-only directory. It does
not establish live dynamic generation or registered search parity.

### Recorded dynamic population

The Linux replay harness compared nine recorded attempts. Eight complete
captures matched the Python inventories, including producer bindings,
material counts, tick records and connected fluid replacements. Both
decoders rejected the truncated capture with a coverage failure. The
Python harness replaces process launch, memory admission and live identity
checks for offline replay. These results establish decoder parity only.

A full farm inventory exceeded the receipt parser's two-million-token
budget. Inventory metadata now has a separate limit of 64 MiB and four
million counted JSON elements and delimiters. Both parsers retain the
depth limit of 64 and reject duplicate keys. Receipt limits are unchanged.

### Dynamic cleanup plan replay

Four Iron and four Gold captures matched Python on decoded Litematic NBT
and plan text. The comparison verified both artifact hashes before
normalizing the digest field. A separate negative test confirmed that
the incomplete attempt returned no plan or artifact. The Rust unit test
also rejected a changed seed, changed tick prefix and changed chunk.

The fixtures used synthetic schematics and derived player coordinates
or tick order. They exercise the native rendering and report validation
paths. The live checks below exercise the registered dependencies separately.

### Registered worker checks on Linux

The registered tests used a separate read-only checkout, disposable writable
directories and an empty worker PATH. Python ran the comparison harness.
The current and legacy terrain profiles require different host files, so the
Slime scanner ran in its own mount namespace. The five terrain preflight
checks passed with both profiles. Removing the legacy package root made
only the Slime check unavailable.

The registered terrain worker prepared and exported seed-only Iron and
scheduled Gold selections. Both plans retained the finite-inventory limits.
Stale fingerprints, changed hashes and destination collisions were rejected.
The Witch-target Mob batch matched the standalone reference on all row
events, exact selection, re-preparation and decoded schematic data.

The partial Slime fixture exported 28 markers. The complete underground
fixture required 93 marker regions, exceeding the 32-region client budget.
Both implementations rejected it. The partial fixture omits the controller
and is not a buildable farm.

The registered Witch worker calculated and exported all six test
requests. Each route rejected altered result bytes, a missing snapshot and
an occupied destination. Restoring the original files allowed export to a
fresh directory. A deliberately missing standalone 8u514 override had no
effect on registered lookup. These checks verify execution and export
integrity. They do not establish gameplay outcomes or authorize changing a
registered installation.

#### Registered worker measurements

The versioned `registered_v1` fixtures replayed twice against Python at
`db814349cc0ab489606688bcc5b10eee58c4632a` and the Rust release desktop.
Seed reading, ordinary export, invalid input and interrupted input had zero
mismatches and zero skips. The interrupt test checks termination and files
without timing signal delivery. The Rust export request includes the hashes
required by the new worker.

All six live Witch requests passed twice with zero skipped actions.
Only the Rust worker was timed for those requests. The live checks measure
the registered workflow and do not compare numerical results against Python.

Each pair lists the first run and a repeat in a fresh process on the same
Linux host. OS caches remained intact. Peak RSS comes from `wait4`, includes
memory inherited before exec and does not sum concurrent processes.

| Request | Worker | Elapsed (ms) | Peak RSS (KiB) |
| --- | --- | ---: | ---: |
| seed | Python | 78.61 / 76.40 | 26848 / 26844 |
| seed | Rust | 3.00 / 2.75 | 26764 / 27016 |
| export | Python | 77.58 / 84.98 | 26864 / 26952 |
| export | Rust | 2.93 / 3.90 | 26680 / 26836 |
| invalid | Python | 66.08 / 70.20 | 26804 / 27084 |
| invalid | Rust | 3.12 / 4.32 | 26832 / 26768 |
| arithmetic compute | Rust | 535.15 / 530.81 | 27040 / 26784 |
| arithmetic export | Rust | 357.18 / 374.01 | 27036 / 26960 |
| quad schedule compute | Rust | 5.59 / 4.73 | 26932 / 27020 |
| quad schedule export | Rust | 4.47 / 5.42 | 26860 / 27060 |
| quad scene compute | Rust | 27.79 / 25.17 | 27384 / 27380 |
| quad scene export | Rust | 8.12 / 7.94 | 26908 / 26760 |
| quad perimeter compute | Rust | 321.99 / 319.10 | 58372 / 58568 |
| quad perimeter export | Rust | 43.45 / 42.77 | 26948 / 26768 |
| quad perimeter search compute | Rust | 1418.08 / 1408.13 | 67684 / 63040 |
| quad perimeter search export | Rust | 29.54 / 31.40 | 26960 / 26780 |
| advanced witch compute | Rust | 41.24 / 45.15 | 26948 / 27004 |
| advanced witch export | Rust | 9.61 / 20.54 | 26752 / 26612 |
