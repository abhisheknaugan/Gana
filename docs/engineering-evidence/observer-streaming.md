# Multi-observer streaming

World and vegetation streaming accept dynamically sized observer sets. The
runtime builds a balanced spatial index over distinct positions and uses
nearest-bound queries to rank work. Small sets use a direct scan. World catalog
queries coalesce observers in the same cell before filtering by exact distance.
The loader tracks outstanding requests against its configured capacity and grows
storage with demand. Vegetation selects nearby chunks in distance order and
reuses selections while observers remain unchanged. Large scatter regions are
split into bounded tiles with stable global candidate coordinates.

## Evidence

Focused tests compare indexed distances and chunk selection against linear
references, exercise more than 64 observers and 4,096 pending requests, and
compare tiled scatter against a single region. A synthetic Windows release
benchmark with 4,000 observers and 2,000 bounds measured 0.446 ms to build the
index, 0.527 ms for indexed queries and 23.142 ms for linear queries. Results
matched. These are CPU timings for the synthetic workload, with no GPU or IO.

## Remaining work

Prediction, rapid reversal tests under sustained memory pressure and adaptive
residency budgets remain open under W04. The loader still uses one worker.
Overlapping spatial bounds can degrade index traversal, and resident chunks,
instances and pending requests consume real memory. Large vegetation chunks can
still take substantial time to generate in one update. Coordinates retain their
existing representable range. Representative hardware and end to end profiling
are still needed.
