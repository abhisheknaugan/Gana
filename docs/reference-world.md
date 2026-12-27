# Reference world fixture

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
```

Use `--tiles 2 --seed 42` for a smaller fixture. The default seed is 42 and the
supported tile count is 1 through 10 per side. Terrain cells use external
terrain bundles. Routes visit every tile in a serpentine path and return to
the start. The walk profile samples at 125 m intervals and the vehicle profile
at 1,000 m intervals. These are spatial streaming profiles. They do not drive
a character or vehicle at the corresponding physical speeds.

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

## Remaining acceptance work

The fixture has no HLOD proxies, animated character or full gameplay loop.
It does not measure rendered frame times, actual vehicle travel, process
memory, GPU memory or persisted world edits. Complete the authored showcase,
run physical traversal and recovery tests, and measure the declared hardware
and platform targets before closing the V1-11 release gates.
