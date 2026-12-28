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

## Remaining work

The index and document codecs still reside in memory. Large-bound queries scan
the sparse item set, so workloads with many overlapping large items need a
hierarchical index and representative profiling. Cell coordinates remain signed
32-bit values. Loading very large documents needs incremental IO and memory
qualification. This result does not qualify W01 for production.
