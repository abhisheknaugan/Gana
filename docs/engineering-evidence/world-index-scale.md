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

The sparse bounds use a lazily built bounding hierarchy. Edits invalidate the
hierarchy and queries rebuild it on demand. A Windows release run with 40,000
spatially separated large bounds and 1,000 queries measured 6.365 ms cold build,
0.433 ms indexed queries and 87.001 ms linear queries. The outputs matched.

World index and catalog files now read and write records incrementally through
buffered IO. Writes use a temporary file and sync before replacement. Tests cover
round trips, old byte ceilings and failed writes preserving the original file.

## Remaining work

The index and catalog remain resident in memory. Queries with heavily overlapping
bounds can visit many hierarchy nodes. Frequent edits can trigger repeated
rebuilds. Cell coordinates remain signed 32-bit values. Large-world memory,
mutation and IO qualification remain open. This result does not qualify W01 for
production.
