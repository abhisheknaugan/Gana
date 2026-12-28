# World index scale

World partition and cell catalog documents no longer reject content based on the
former 16 MiB document size, 100,000 items or one million cell references. Items
covering more than 4,096 cells store their bounds once. Queries include these
items and filter against their exact bounds. Small items retain the cell index.
Existing version 1 index and version 1 and 2 catalog formats remain readable.

## Evidence

On Windows, `cargo test -p gana_core index_round_trips_beyond_legacy_item_and_byte_limits --offline -- --ignored --nocapture`
passed a synthetic 700,000-item round trip exceeding 16 MiB in 3.64 seconds of
debug test time. Focused tests cover large overhangs, overlapping sparse spans,
ordered cell iteration, moves, coordinate-edge queries and catalog round trips.
Workspace tests cover streaming and invalid observer handling.

The sparse bounds use a lazily built bounding hierarchy. A Windows release run with 40,000
spatially separated large bounds and 1,000 queries measured 6.365 ms cold build,
0.433 ms indexed queries and 87.001 ms linear queries. The outputs matched.

World index and catalog files now read and write records incrementally through
buffered IO. Writes use a temporary file and sync before replacement. Tests cover
round trips, old byte ceilings and failed writes preserving the original file.

Moves of existing large bounds refit their leaf and ancestor bounds. The hierarchy
is rebuilt on demand after insertions, removals or excessive estimated spatial
cost. The editor reuses its export index and refreshes it from the current scene.
A synthetic Windows release run with 10,000 large bounds and 50 small moves
measured 0.009 ms for refits and 90.085 ms for 50 full rebuilds. Tests compare
refitted queries with a linear scan and cover invalid scene rollback.

Scene refresh can retain transform and local-bound snapshots. It reuses world
bounds when both inputs match and recalculates changed bounds after mesh,
collider or hierarchy edits. The editor export uses this cache. Direct index
edits invalidate affected cached entries. A Windows release run with 50,000
objects and ten sparse edits measured 94.837 ms total for cached refreshes and
151.770 ms for full rebuilds. Each refresh reused 49,999 bounds.

## Remaining work

The index and catalog remain resident in memory. Queries with heavily overlapping
bounds can visit many hierarchy nodes. Insertions, removals and major
rearrangements can trigger repeated rebuilds. Scene refresh still scans scene
objects and retains extra snapshots when caching is enabled. Cell coordinates
remain signed 32-bit values. Large-world memory,
mutation and IO qualification remain open. This result does not qualify W01 for
production.
