# Reference world fixture

## Alpine showcase

Generate a separate alpine world with continuous domain-warped ridges, a glacial
basin, 129 by 129 samples per tile, height-based surface layers, fog and a
procedural sky. The original streaming fixture remains unchanged.

```powershell
cargo run --release -p gana_runtime --bin gana_reference_world -- C:\worlds\alpine --tiles 4 --seed 42 --alpine
cargo run --release -p gana_player -- --world C:\worlds\alpine --world-play
```

The destination must be new. The showcase is an early procedural landscape. Detailed trees, erosion,
volumetric clouds and cinematic water interaction still need development.

The deterministic fixture provides a 10 km by 10 km tiled landscape for V1-11
streaming checks. It contains 100 aligned 1 km heightfields, height-based terrain
paint, water surfaces, a seeded vegetation profile, a collision platform and
a looping spatial beacon. The terrain uses 33 by 33 samples per tile.

## Generate and check

Choose a new destination. The generator refuses to overwrite an existing world.

```powershell
cargo run --release -p gana_runtime --bin gana_reference_world -- C:\worlds\reference-v1
cargo run --release -p gana_runtime --bin gana_world_traverse -- C:\worlds\reference-v1 C:\worlds\reference-v1\route-walk.json
cargo run --release -p gana_runtime --bin gana_world_traverse -- C:\worlds\reference-v1 C:\worlds\reference-v1\route-vehicle.json
cargo run --release -p gana_player -- --world C:\worlds\reference-v1 --world-play
cargo run --release -p gana_player --bin gana_walk_verify -- C:\worlds\reference-v1 2100
cargo run --release -p gana_player --bin gana_walk_verify -- C:\worlds\reference-v1 grid 10
cargo run --release -p gana_player --bin gana_speed_verify -- C:\worlds\reference-v1 10 30 --hlod C:\worlds\reference-hlod --max-cell-bytes 8388608
```

Use `--tiles 2 --seed 42` for a smaller fixture. The default seed is 42 and the
supported tile count is 1 through 10 per side. Terrain cells use external
terrain bundles. Routes visit every tile in a serpentine path and return to
the start. The walk profile samples at 125 m intervals and the vehicle profile
at 1,000 m intervals. These are spatial streaming profiles. They do not drive
a character or vehicle at the corresponding physical speeds.

The separate walk verifier drives the normal character controller at fixed
60 Hz. Distance mode walks along positive world X and back from the authored
spawn. Grid mode visits tile centers in a serpentine route and returns along
the same path. Pass the generated fixture's tile count per side. Choose a
distance that stays inside the world. The verifier waits for streaming, coordinates
origin shifts and fails on stalls, falling below the safety floor or exceeding
its tick budget. The report includes ground contact ticks, origin shifts,
scene installations, waypoints and peak estimated resident cell bytes as JSON. Wall time includes
streaming waits. This check runs without rendering or audio output and does
not simulate a vehicle.

The speed verifier follows the same grid using the collision-aware character
controller at a requested speed in units per second. It accepts speeds from
0.1 through 100. The optional HLOD directory exercises proxy selection while
traveling. The optional cell byte budget fails the run before the next tick if
estimated resident cell memory exceeds the limit. Bake the HLOD directory first
using `gana_world_hlod`. Graph-controlled scenes reject HLOD probing.

The [speed report](../benchmarks/reference-speed-windows-ryzen7900x.json) records
three release runs at 30 units per second across the 10 km grid and back.
Each reached 198 waypoints, shifted origin 61 times and selected a proxy for
2,519 ticks. Peak estimated cell memory was 223,920 bytes. Sampled process
working-set peaks were approximately 7.9 MiB. The 10 ms sampling interval can
miss the final peak. Headless wall time after opening was 2.64 to 2.66 seconds.
This is a speed and collision probe. It does not simulate vehicle dynamics or
measure GPU memory, rendered frame times or audio output.

For a kinematic vehicle with steering, braking and optional resident HLOD
selection, run the following against the same exported world and bake.

```powershell
cargo run --release -p gana_player --bin gana_vehicle_verify -- C:\worlds\reference-v1 10 35 --hlod C:\worlds\reference-hlod --max-cell-bytes 8388608
```

This verifier requires static collision. Its proxy counts describe selection
activity and do not measure rendered frame times.

On Windows, reproduce the sampled working-set report with the release binary and
the baked HLOD directory. Choose a new output path to preserve prior results.

```powershell
cargo build --release -p gana_player --bin gana_speed_verify
cargo run --release -p gana_runtime --bin gana_world_hlod -- C:\worlds\reference-v1 C:\worlds\reference-hlod 150 --grid 32
.\tools\measure_reference_speed.ps1 -Executable .\target\release\gana_speed_verify.exe -World C:\worlds\reference-v1 -Hlod C:\worlds\reference-hlod -Output C:\worlds\speed-report.json
```

The verifier checks required cells and terrain IDs, snapshots, load failures,
budget exclusions and peak serialized and estimated resident cell memory.
The fixture sets initial limits of 4 MiB serialized and 8 MiB estimated.
These limits apply to this low-resolution fixture only. They exclude process
memory, global resources and GPU allocations.

## Local measurements

Three release-build runs on Windows, AMD Ryzen 9 7900X, are recorded in the
[measurement report](../benchmarks/reference-world-windows-ryzen7900x.json).
The generated world was already in the OS file cache. Walk runs visited 1,585
stops and peaked at 223,920 estimated cell bytes. Vehicle runs visited 199
stops and peaked at 128,216 bytes. Load p95 was approximately 2.6 ms.
Wall time includes process startup and JSON output. These are provisional
measurements of the local fixture.

Three release-build grid walks on the same Windows Ryzen 9 7900X are recorded
in the [walk report](../benchmarks/reference-walk-windows-ryzen7900x.json).
Each run reached 198 waypoints over approximately 198 km, with 2,375,784
fixed ticks, 61 origin shifts and a peak of 223,920 estimated resident cell
bytes. The verifier took 8.19 to 8.38 seconds after world opening. This is
headless simulation time and excludes initial loading, rendering and audio.

## Remaining acceptance work

The fixture ships without HLOD proxies. The optional world HLOD baker can
generate static cell proxies, though this fixture has only two eligible objects.
It has no animated character or full gameplay loop.
The walk verifier covers the specified path. The speed probe samples process
working set. Neither measures rendered frame times, vehicle dynamics or GPU memory. Headless
transform checkpoint recovery is covered by separate player tests. Complete the
authored showcase, run vehicle traversal and measure the declared hardware
and platform targets before closing the V1-11 release gates.
# World mesh pages

Export a world with independently stored mesh and terrain documents using
`cargo run -p gana_runtime --bin gana_world_export -- SCENE_OR_BUNDLE NEW_DIRECTORY CELL_SIZE --asset-bundles`.
Use `plan SCENE_OR_BUNDLE CELL_SIZE --asset-bundles --json` to inspect the
serialized cell sizes before exporting. The editor's world bundle export uses
this storage mode. Existing inline worlds remain readable.

The streamed player and editor preview cache verified external mesh revisions.
The runtime API exposes `StreamedWorld::with_asset_caches` and
`mesh_cache_stats` for custom budgets and counters. The cache budget excludes
meshes retained by active scenes, temporary decoding buffers and GPU allocations.
Decoded estimates count shared textures conservatively per cached mesh.
An oversized mesh bypasses the cache and remains subject to the cell budgets.

Run the synthetic release benchmark with
`cargo test -p gana_runtime --lib --release shared_textured_mesh_cache_benchmark -- --ignored --nocapture`.
It compares independent cell loads with shared verified mesh pages and reports
estimated mesh storage and elapsed time. Results depend on the machine and filesystem.

On one Windows release run, the synthetic 16-cell fixture took 47.8 ms with independent
loads and 10.0 ms with caching. Estimated mesh storage was 4,203,872 bytes across
independent loads versus 262,752 bytes in the cache. This is a single fixture run,
not a general performance guarantee.
