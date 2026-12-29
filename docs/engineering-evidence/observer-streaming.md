# Multi-observer streaming

World and vegetation streaming accept dynamically sized observer sets. The
runtime builds a balanced spatial index over distinct positions and uses
nearest-bound queries to rank work. Small sets use a direct scan. World catalog
queries coalesce observers in the same cell before filtering by exact distance.
The loader tracks outstanding requests against its configured capacity and grows
storage with demand. Vegetation selects nearby chunks in distance order and
reuses selections while observers remain unchanged. Large scatter regions are
split into bounded tiles with stable global candidate coordinates.

`StreamedWorld::update_predicted` accepts world-space positions and velocities,
with a configurable time horizon and sample count. Current demand and explicit
pins outrank forecast cells. Forecast cells share normal residency and byte
budgets, and stale loads are cancelled on direction changes. The forecast uses
discrete constant-velocity samples, so fast motion between samples may miss
cells. Existing update methods retain their non-predictive behavior.

`set_load_workers` enables concurrent uncached cell IO and decoding. Worker
count cannot exceed the in-flight budget, and changes require drained requests.
Cache-enabled worlds retain their shared single-worker caches. All workers use
the same cell coverage validation, persistent changes and cancellation checks.

`WorldMemoryGovernor` uses caller-supplied available system memory to adjust
the decoded cell budget. It subtracts the reserved headroom from available
memory, combines that with current resident bytes, and clamps the result to
the configured range. Reductions take effect immediately on the next streaming
update. Increases require consecutive samples and are limited by a recovery
step. `apply_memory_pressure` leaves other budgets unchanged. The caller must
provide a trustworthy memory sample and handle `below_reserve` when the minimum
budget cannot leave enough headroom.

Resident serialized and estimated bytes use an incremental ledger. Installs,
evictions and persistent edits update the totals, so budget checks do not scan
every resident cell. Wide internal totals preserve accounting after saturation.

## Evidence

Focused tests compare indexed distances and chunk selection against linear
references, exercise more than 64 observers and 4,096 pending requests, and
compare tiled scatter against a single region. A synthetic Windows release
benchmark with 4,000 observers and 2,000 bounds measured 0.446 ms to build the
index, 0.527 ms for indexed queries and 23.142 ms for linear queries. Results
matched. These are CPU timings for the synthetic workload, with no GPU or IO.
Integration tests exercise forward and reverse prediction under a cell budget,
pin priority, invalid motion, and concurrent worker cancellation.
The pressure integration test cycles budget reductions and recovery while
reversing forecasts. Ledger tests cover replacement, removal and saturation.
The Windows release synthetic ledger benchmark measured approximately 0.2 µs
for 500 total reads across 30,000 cells, versus 26.1 ms for repeated map sums.
Both paths returned the same total. The benchmark excludes ledger updates.

## Remaining work

Long-running pressure qualification and shared-cache parallelism remain open
under W04. Parallel IO and decoding have not been qualified on representative
storage hardware. The governor estimates decoded cell residency only. It does
not measure process RSS, GPU memory, transient decoding or other allocations.
Overlapping spatial bounds can degrade index traversal, and resident chunks,
instances and pending requests consume real memory. Large vegetation chunks can
still take substantial time to generate in one update. Coordinates retain their
existing representable range. Representative hardware and end to end profiling
are still needed.
