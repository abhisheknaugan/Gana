# Terrain boundary tessellation

V1-09 covers terrain LOD and seams. The chunk builder now retains each original
heightfield sample along tile boundaries at every LOD. Boundary cells connect
these samples to the coarse interior with triangle fans. Vertical skirts were
removed from the draw and shadow geometry to avoid overlapping surfaces.

Tests compare shared positions, normals, UVs and boundary segments across LODs,
including steep heights and partial tiles. They check upward triangle winding.
Separate heightfields still need matching borders and shared normals through the
terrain seam tools. GPU shadow bias and material discontinuities can also produce
visible lines. Representative editor and runtime image qualification remains open.

The Windows editor now discovers touching, aligned terrain instances and shares
border normals through the same core seam baker used by the runtime. Height
changes invalidate the affected neighborhood. Unchanged snapshots reuse the
published normals. The preview processes a bounded number of tiles per frame,
prioritizing visible objects. Invalid or mismatched neighborhoods retain their
ordinary local normals until the geometry is repaired. Rotated, scaled,
parented and vertically offset terrain remains outside this aligned seam path.

Shared-border analysis and runtime seam groups no longer reject selections above
256 tiles. A spatial bounds tree finds touching tiles, including corners, and
group discovery walks the resulting adjacency lists. The resumable baker validates
and processes touching pairs. Large selections still need frame-time qualification.

The core test `large_terrain_selection_discovers_only_touching_pairs` exercises
289 tiles and compares incremental and synchronous normals. The runtime test
`shared_normals_publish_for_more_than_256_terrain_tiles` covers discovery,
publication and reuse.

The Windows player now discovers aligned, matching terrain neighborhoods in
the scene pass and publishes shared normals through the runtime terrain cache.
Unchanged inputs reuse discovery. Changed heights, placements and streamed
terrain membership trigger rediscovery. Invalid or mismatched neighborhoods
keep local normals. Tiles incident to a bad border are excluded while other
matching connected areas retain shared normals. Rotated, scaled, parented and vertically offset terrain
remains outside the aligned path.

Discovery runs on a single worker using shared height snapshots. New requests
cancel older searches at checkpoints, and stale results are discarded.
When streaming only adds tiles, a valid in-flight snapshot may finish before
the expanded scene is requested. Changes to existing placements or height
storage still supersede it. Identical groups retain their cached normals and
in-progress bake work when other groups are added or removed.
Unchanged published groups remain usable during rediscovery. Snapshot capture
and worker scheduling still run on the render thread. Streaming transitions
and large-world rediscovery need frame-time qualification. The runtime test
`automatic_seams_publish_reuse_and_recover_after_edits` covers publication,
reuse, mismatch fallback and recovery. A connected-world test also checks
that a bad border does not disable distant matching tiles.

The synthetic Windows debug test `benchmark_automatic_seam_discovery` used
1,024 flat tiles on a Ryzen 9 7900X with Rust 1.100.1. One run measured
0.895 ms to schedule discovery, 17.017 ms to observe completion, and
0.339 ms p50 and 0.354 ms p95 for unchanged-input checks over 100 calls.
Completion includes polling delay. This run excludes rendering and does not
qualify release-build frame times or streaming under sustained movement.

~~~text
cargo test -p gana_runtime benchmark_automatic_seam_discovery --lib -- --ignored --nocapture
~~~

The editor test covers shared normals, cache reuse, sculpt invalidation and
placement changes. Large connected neighborhoods still require bake budgets
and memory qualification. Visual qualification remains open.

Incremental alignment now also budgets touching-pair queries by source tile.
Both editor and runtime use this path. Pair order matches the synchronous
reference, including overlapping bounds. Tree construction also advances one
tile at a time using a compressed spatial radix tree. Coincident centers use
tile indices to distinguish keys. Query traversal and ordered pair emission
also resume within a tile. A budget unit covers one alignment operation or up
to 32 tree operations. Dense overlapping bounds still require quadratic output.

On Windows debug, a synthetic 4,096-tile grid with 64 raw operations per step
measured 3.586 ms total tree construction, 71 us p95 per build step and 133 us
peak. Query steps measured 5.3 us p95 and 85.3 us peak. These step sizes differ
from the editor and runtime budget units.
This measures CPU search only. Reproduce with
`cargo test -p gana_core benchmark_budgeted_pair_search --lib -- --ignored --nocapture`.

The normal baker reuses the set of tiles containing a sample until a tile
boundary changes that membership. This avoids scanning all neighbors at every
sample of a long shared edge. Tests compare membership at uneven junctions in
both orientations. A Windows debug synthetic 16-strip membership-only run
measured 89.4 us for per-sample scanning and 21.4 us for cached runs. This
single run excludes normal calculation and rendering. Reproduce with
`cargo test -p gana_core benchmark_cached_seam_membership_runs --lib -- --ignored --nocapture`.

The synthetic Windows release CPU benchmark built 256 tiles four times per LOD
from a 257 by 257 heightfield with 16 cells per tile. Measured totals for LODs 0
through 4 were 5.04, 4.61, 2.90, 2.33 and 1.82 ms. These are one-run CPU build
times, without GPU rendering or a baseline comparison. Reproduce with
`cargo test --release -p gana_core benchmark_stitched_terrain_chunks -- --ignored --nocapture`.
