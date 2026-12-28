# Production bottleneck audit

The later [V1 production review](v1-production-review.md) records additional
integration findings, measured checks and the scope freeze decision.

## Purpose and evidence

Gana should let developers author large worlds and choose their quality and hardware targets. The engine should manage the working set, explain pressure and provide ways to recover. A finite machine still needs bounded allocations, validated input and explicit failure handling. Those protections should apply to individual operations and resident data, with partitioning or external storage for larger projects.

This review follows the source at the checkpoint preceding this change. It combines source inspection with the existing [V1 readiness review](v1-readiness-review.md). It is a risk inventory and implementation plan. It does not establish production performance or prove that every possible bottleneck has been found.

The [named limit inventory](engine-limit-inventory.tsv) lists syntactically named, single-line Rust constants under crate source directories. It includes private and test declarations, aliases and some graphics API constants. Inline checks, configuration defaults, multiline declarations, dependencies and device limits require manual review. The Rust tool in `tools/engine_limit_inventory.rs` checks the inventory in CI. Run it with the `write` argument after reviewing changes to named limits.

## 1. Content and scene storage

- **B01 · Release blocker · Whole scene size.** [Scene IO](../crates/gana_core/src/scene_io.rs) caps scene text at 32 MiB and objects at 100,000. Embedded mesh and texture data can consume the byte allowance long before the object count. Terrain bundles move some data outside the scene, but do not solve general asset storage. Use stable references to independently cooked products and partitioned scene records. Preserve legacy loading and report the exact offending record.
- **B02 · Release blocker · Source import size.** [Model import](../crates/gana_assets/src/lib.rs) limits source files, JSON, buffers and mesh complexity. Valid large models can exceed these bounds. Retain checked decoding and reject malformed input, then support partitioned products, streaming and explicit importer profiles for legitimate large content. Test a valid asset over each current boundary and hostile inputs separately.
- **B03 · Release blocker · Catalog scale.** [Source discovery](../crates/gana_assets/src/project.rs) processes filesystem batches without a fixed total entry or model count. The editor scans on a cancellable worker and publishes the completed catalog in path order. The [registry](../crates/gana_assets/src/registry.rs) streams bounded records without aggregate asset, byte or edge caps. A synthetic release fixture saved and loaded 50,007 assets and 300,006 edges in 295 ms across a 19.5 MB file. The registry maintains a reverse dependency index for incremental reimport queries. A separate 20,000-asset fixture measured 100 queries in 124 µs versus 54.5 ms rebuilding the reverse graph for each query. Index construction and memory are excluded from that query timing. The editor caches matching source indices. A synthetic 50,000-entry fixture measured 100 warm pages in 92 µs versus 177 ms for 100 full scans. The first search took 2.55 ms. The editor now moves model paths into the project catalog and keeps only media in the content catalog, avoiding duplicate model paths. Completed catalogs and the graph remain in memory. The asset library and CLI now support disk-backed source pages with an eight-page cache. The editor opens these catalogs for individual inspection and import, with cancellable background search. Bulk indexing streams source records on the worker. Read-only dependency snapshots now store paths and both edge directions on disk. A synthetic release fixture with 50,000 assets and 45,000 edges produced a 4,708,922-byte snapshot in 11.1 ms and opened it in 5.6 ms. 100 disk queries took 516 us versus 49 us in memory. The 32-page row cache is included in the disk timing. Run `cargo test --release -p gana_assets --lib disk_dependency_query_benchmark -- --ignored --nocapture`. The editor shares registry snapshots with its watcher. Registry maps now share 64 copy-on-write shards and immutable adjacency sets. Bulk edits can still touch every shard. Saved-file conflict detection uses streamed fingerprints. A synthetic 50,000-asset, 49,999-edge release fixture measured a 1 us sharded snapshot, a 1.30 ms high-fanout update, 30.3 ms to save and hash, and 9.6 ms to hash the file. The previous deep copy measured 15.5 ms on the same fixture. Run `cargo test --release -p gana_assets --lib registry_snapshot_ownership_benchmark -- --ignored --nocapture`. The live registry remains in memory. Editor snapshot operations now run on a worker. Representative scale validation remains open. Run `cargo test --release -p gana_assets streaming_registry_exceeds_previous_limits -- --ignored --nocapture` and `cargo test --release -p gana_assets reverse_index_query_benchmark -- --ignored --nocapture`.
  B03 scale fixture on Windows 11 Pro with a Ryzen 9 7900X used 250,000 assets and
  979,520 edges across textures, materials and models. A release run built the
  graph in 658 ms, took a 0.6 µs snapshot, edited 128 models in 42 ms and
  exported a 35.8 MB index in 230 ms. Opening took 12.1 ms. A disk query
  returned 1,900 affected assets in 33 ms and matched the live graph.
  Windows reported a sampled peak process working set of 142.8 MiB for the
  full benchmark. This synthetic fixture excludes real source decoding and
  filesystem watching. Run `cargo test --release -p gana_assets --lib large_dependency_graph_scale_benchmark -- --ignored --nocapture`.

  A separate filesystem fixture indexes and decodes 1,000 copies of the checked-in
  courtyard OBJ with a shared material and texture. A Windows release run took
  524 ms to index, 343 ms to decode, 60 ms to initialize the watcher and 122 ms
  to detect a material edit and report all 1,000 dependent models. File creation
  is excluded. The copies share small source content, so these results do not
  qualify a heterogeneous production project. Run
  `cargo test --release -p gana_assets --test sample_dependency_workflow sample_project_scale_benchmark -- --ignored --nocapture`.
  The regular sample workflow test also checks reimport fingerprints and staged
  dependency relinking against the checked-in OBJ and MTL files.

  Watch scans now update the existing baseline in place. A synthetic release
  benchmark of ten scans over 250,000 stamps measured 79 ms streamed versus
  211 ms rebuilding the observation map. Filesystem IO is excluded, so the
  measurement does not predict total polling time. The 1,000-model filesystem
  workflow also passed after the change. Run
  `cargo test --release -p gana_assets --lib streaming_debounce_benchmark -- --ignored --nocapture`.

- **B04 · High · Per asset mesh and texture limits.** [Meshes](../crates/gana_core/src/mesh.rs) allow 200,000 vertices and 300,000 triangles. [Textures](../crates/gana_core/src/texture.rs) limit the side to 1024 and payload to 8 MiB. Evaluate tiled textures, mip streaming and mesh sections with stable asset identity. Measure peak decode memory and visible quality on large valid assets.

  Offline PNG conversion now emits individual RGBA8 tiles and a coordinate
  manifest for sources up to 4096 pixels per side and 64 MiB on disk. A generated
  4096x4096 PNG decoded into 16 tiles in 238 ms in a Windows release run, excluding
  generation and file writes. The decoded source scan remains resident. Automatic
  tiled material sampling, mesh partitioning qualification and peak memory
  measurement remain open. Run
  `cargo test --release -p gana_assets --lib tiled_png_scale_benchmark -- --ignored --nocapture`.

  The virtual texture compiler now builds usage-aware page pyramids. The runtime
  reads checked pages through the existing residency cache and can upload them
  to individual OpenGL textures. Tests cover corrupt pages, fallback, retry and
  failed GPU uploads using a mock API. An opt-in atlas and page table now drive
  base-color and directional depth sampling, with per-tap page resolution and
  cross-page filtering. The Windows WGL pixel smoke passed for fallback and
  filtering across the UV wrap seam. Twenty synthetic 4096x4096 page tables
  with 512 requested fine pages took 50.5 ms in a release run. Reuse tables until
  the streamer revision changes. Run
  `cargo test --release -p gana_runtime --lib virtual_page_table_scale_benchmark -- --ignored --nocapture`.
  The material shader also supports virtual normal, metallic-roughness, emissive
  and occlusion channels. The atlas checks channel usage before binding. The
  Windows WGL smoke exercises each channel and checks emissive and occlusion
  readback. The shader can bind all five virtual channels together using the
  material texture units and five page-table units. A WGL readback verifies
  simultaneous base-color and emissive sampling with all channels bound.
  An optional worker now reads checked pages with a bounded queue. Cancellation
  discards stale results and failed reads retain the resident ancestor. A Windows
  release fixture with 341 pages from a generated 512x512 texture measured 23.8 ms on the
  synchronous caller versus 1.64 ms in asynchronous scheduling and polling calls.
  Async wall time was 23.5 ms. The synchronous run ran first and may warm the OS
  cache. GPU uploads and source generation are excluded. Run
  `cargo test --release -p gana_runtime --test virtual_texture_workflow async_virtual_page_read_benchmark -- --ignored --nocapture`.
  The editor content inspector now builds virtual products from selected PNGs on
  a worker. Existing output folders are preserved. Scene documents now store
  project-relative material bindings, with validated shared source resolution.
  Reimport remaps bindings or rejects incompatible material slots. A runtime
  scene registry deduplicates manifest registrations, checks channel usage and
  connects scene slots to the asynchronous page streamer. Opt-in scene draws
  bind virtual channels after ordinary material factors. The caller installs
  GPU tables and binds atlases. A WGL smoke verifies scene readback and rejects
  stale registrations. The mesh inspector assigns and removes project-relative
  virtual maps with channel validation and undo. The editor displays a bounded
  preview mip assembled from checked pages on a worker. Windows GPU readback
  verifies the preview upload. Bundle saves copy checked products, and updates
  reject conflicts with existing products. A relocation test verifies local
  resolution and failed-copy isolation. Game export includes the products.
  The standalone player primes roots and streams projected pages through bounded
  GPU atlases. It reuses residency for depth rendering and reports failed reads.
  Windows pixel smoke covers shared atlas tables and exported player streaming.
  A Windows release CPU run planned requests for 32 synthetic textures across
  1,024 instances over 100 frames. The earlier median planning time was 163.1 µs
  and p95 was 171.2 µs. Combined texture budgeting measured 171.8 µs median
  and 181.9 µs p95 on the same synthetic CPU fixture. Requests coarsen when the visible working set exceeds its
  share of available slots. The test excludes page reads, GPU uploads and drawing.
  Oversized UV ranges stop enumerating pages once the slot budget is exceeded.
  Run `cargo test --release -p gana_runtime --lib projected_virtual_requests_scale_benchmark -- --ignored --nocapture`.
  Repeated UV demands now merge before budgeting. Under scarce residency, the
  planner assigns shares to the highest-coverage texture bands and preserves
  root fallback for the rest. Regression tests cover equal bands, remainders and
  budgets smaller than the texture count. Run
  `cargo test --release -p gana_runtime --lib repeated_virtual_demands_benchmark -- --ignored --nocapture`
  to compare repeated-layout planning with the unmerged path. A Windows release
  CPU fixture with 8,192 repeated demands and 64 slots measured 3.65 ms per plan
  before merging and 61 µs after merging. This synthetic measurement excludes IO
  and GPU work. Visual quality under sustained multi-texture pressure still
  requires qualification.
  The editor now streams visible pages through the same GPU controller. Windows
  shader pixel readback and depth binding passed. Manifest resolution, root reads
  and initial table generation run on a cancellable worker. GPU installation
  advances in bounded operations and bytes across frames, allowing a single
  oversized operation to progress. Page changes now upload affected table regions
  instead of rebuilding and uploading the entire table. Installs and evictions
  update descendants at each finer mip. A regression compares incremental
  results with full rebuilds, including non-power-of-two dimensions and failed
  page invalidation. A Windows GPU smoke reads back the updated tables.
  A Windows release CPU fixture with a 4096x4096 source and 512 resident fine
  pages measured 3.37 ms per full table, 237 ns per single fine region and
  884 µs for the regions of one mip 6 page. This excludes GPU transfers, IO
  and drawing. Coarse updates may cover large regions. Run
  `cargo test --release -p gana_runtime --lib virtual_page_table_region_benchmark -- --ignored --nocapture`.
  A moving Windows release reference uses 64 UV patches, four 1024-square
  products and 180 frames. On RTX 4070, per-mesh budgeting produced 254 uploads
  and 194 evictions. Budgeting the combined per-texture working set including
  ancestors produced 64 uploads and 4 evictions. Preparation CPU p95 was
  142.5 µs in the later run, with a maximum additional global mip bias of 3.
  The bias reduces detail under pressure. IO scheduling can change counts between
  runs. GPU query intervals cover the whole frame. Run
  `cargo test --release -p gana_player --test virtual_texture_profile moving_virtual_texture_profile_gpu -- --ignored --nocapture`.
  Broader hardware, visual quality and sustained production GPU qualification remain open.

  Complete-chain texture eviction now uses an ordered usage index. A Windows
  release CPU fixture with 50,000 entries measured 46.9 ms for 100 four-entry
  plans using a full scan and sort, and 21.2 µs using the index. Five frames of
  50,000 touches took 8.1 ms with map-only bookkeeping and 13.5 ms with the
  index. This synthetic measurement excludes GPU work and source validation. Run
  `cargo test --release -p gana_runtime --lib indexed_texture_eviction_benchmark -- --ignored --nocapture`.
  Mock traversal checks shared shadow and main usage across disjoint areas and
  return travel. Target GPU traversal remains open under R04.
- **B05 · High · Cache products.** [Asset cache](../crates/gana_assets/src/cache.rs) and [cache products](../crates/gana_assets/src/cache_product.rs) have separate snapshot and product bounds. Establish how large imports split into independently invalidated products. Verify interrupted writes, cache eviction and deterministic recooking.

## 2. World and terrain

- **B06 · Release blocker · Terrain granularity.** [Terrain](../crates/gana_core/src/terrain.rs) bounds field sides to 257 and scene terrain counts to 256. [Heightmap decoding](../crates/gana_core/src/terrain_pgm.rs) supports a larger tiled input, while scene bundles still limit total samples and bytes. Treat these as chunk boundaries, and stream a directory of tiles. Test seams, collision and edits across partitions beyond the current aggregate limits.
- **B07 · High · Partition index size.** [World partition](../crates/gana_core/src/world_partition.rs) caps items, references, index bytes and cells per item. Large spanning objects can amplify references. Use hierarchical or paged indexes and a separate strategy for large bounds. Measure query work and index size as world extent grows.
- **B08 · High · Streaming controls.** [World streaming](../crates/gana_runtime/src/world_stream.rs) has configurable distances, resident cell and in-flight counts, with validation bounds. Cell count alone does not describe byte cost. Combine byte, latency and priority controls with hysteresis. Test dense and sparse cells, rapid reversals and multiple observers.
- **B09 · High · Global data and copies.** [World cells](../crates/gana_core/src/world_cells.rs) combine resident cells with global scene data. Streaming cells alone does not bound the global working set. Account for global data and transient copies separately, and measure their growth with content.
- **B10 · High · Generation bursts.** [Terrain preparation](../crates/gana_runtime/src/scene_terrain.rs) can share a build budget across new, edited and LOD-changing chunks. The Windows player uses 16 builds per prepare, retaining old meshes until replacements are ready. A synthetic release fixture on a Ryzen 9 7900X rebuilt 64 chunks in 8.46 ms unbounded. With four builds per call, the peak was 0.53 ms and total time was 7.87 ms across 17 calls. Results cover one fixture and exclude GPU uploads. Run `cargo test --release -p gana_core --lib terrain_rebuild_work_budget_benchmark -- --ignored --nocapture`. Seam-normal and surface baking work can still occur outside the chunk budget. Profile those costs during traversal.

Terrain surface preparation now avoids generating a full heightfield mesh.
On the same processor, one 257 by 257 painted fixture took 4.25 ms for the
full mesh and 2.26 ms for surface data alone. The
`terrain_surface_preparation_benchmark` test measures this comparison.

Seam refreshes now reuse unchanged connected groups and detect replacement
heightfield storage even when the mesh ID stays the same. A synthetic release
test on the Ryzen 9 7900X measured 3.52 ms for ten full refreshes of 12 groups
and 0.60 ms when refreshing one group each time. This excludes rendering and
GPU uploads. Run `cargo test --release -p gana_runtime --lib benchmark_incremental_seam_groups -- --ignored --nocapture`.
Surface baking and individual large seam groups remain outside the build budget.

The runtime shares baked surfaces when dimensions and immutable paint and layer
inputs match, including across height-only mesh revisions. A synthetic release
test on the Ryzen 9 7900X created 12 painted 257 by 257 terrain caches in
27.30 ms with separate bakes and 2.31 ms with one shared bake. This measures
cache construction, excluding chunk generation and GPU uploads. Run
`cargo test --release -p gana_core --lib benchmark_shared_terrain_surfaces -- --ignored --nocapture`.
Unique surfaces can be baked in row-sized steps. The player limits pixel work
to 64 rows per prepare, independently for its main and shadow terrain caches.
Texture hashing and weight generation now advance with the surface row budget.

Shared-border normal calculation now supports candidate-sample steps. On the
Ryzen 9 7900X, a synthetic 257 by 257 heightmap split into 256 tiles took 2.67 ms
with the previous border map. The new setup took 0.17 ms and 128-sample steps
took 1.12 ms total, with a 0.049 ms peak step. This excludes runtime publication
and chunk rebuilding. Run
`cargo test --release -p gana_core --lib benchmark_incremental_seam_samples -- --ignored --nocapture`.
Layout validation and pair setup were synchronous at this checkpoint. Normal-map publication now
shares immutable samples with render caches. Object-map assembly and comparison
of changed sets remain synchronous. Run
`cargo test --release -p gana_runtime --lib benchmark_shared_seam_publication -- --ignored --nocapture`
to compare sample copying and validation with shared-set publication.
On the Ryzen 9 7900X, 20 synthetic publications of 256 tiles took 8.63 ms
with sample copying and validation, and 0.112 ms with shared-set cloning.
This isolates publication data preparation and excludes cache invalidation,
rendering and GPU uploads.
Layout validation and seam construction now reuse one pair search. On the
Ryzen 9 7900X, 100 synthetic 256-tile setup searches took 2.81 ms with separate
scans and 1.57 ms with shared discovery. Run
`cargo test --release -p gana_core --lib benchmark_shared_terrain_pair_search -- --ignored --nocapture`.
An attempted spatial sweep was slower on this fixture and was not retained.
Normal changes now invalidate only chunks containing changed border samples.
For 256 resident chunks and ten changes, the synthetic test rebuilt 2,560 chunks
in 8.99 ms with full invalidation and 10 chunks in 0.332 ms with targeted
invalidation. Run
`cargo test --release -p gana_core --lib benchmark_targeted_border_invalidation -- --ignored --nocapture`.

Runtime seam setup now uses resolved object and terrain references. On the
Ryzen 9 7900X, 100 synthetic setups with 50,000 unrelated scene objects took
47.45 ms with scene lookup and 0.076 ms with pre-resolved references. The
measurement excludes the initial reference lookup. Run
`cargo test --release -p gana_core --lib benchmark_resolved_seam_layout -- --ignored --nocapture`.
Paint and layer changes preserve height-only seam snapshots, including pending
work. Equal normal sets are adopted without rebuilding chunks. A synthetic
2,000-publication comparison of 1,024 samples took 14.36 ms with repeated
equality checks and 11.40 ms with the shared cache path. Run
`cargo test --release -p gana_core --lib benchmark_equal_border_comparisons -- --ignored --nocapture`.
Tile-pair validation now supports resumable steps. On a synthetic 256-tile
fixture, synchronous setup took 135.8 microseconds. Incremental setup took
19.9 microseconds initially, 255 steps of 128 pairs with a 0.6 microsecond peak,
and 54.3 microseconds to finalize. Total time was 158.5 microseconds. The
frame-budgeted runtime uses a separate 4,096-pair budget across groups. Run
`cargo test --release -p gana_core --lib benchmark_budgeted_seam_setup -- --ignored --nocapture`.
Alignment supports budgeted input capture, validation and grid assignment.
Initial buffer allocation remains synchronous.
Unpainted surface bakes no longer allocate a full default-weight array during
setup or assembly. Weight texture generation now uses the same row budget.
Texture finalization transfers the pixel buffer without copying it. On the
Ryzen 9 7900X, eight synthetic 1024 by 1024 textures took 26.09 ms in deferred
hash finalization versus 0.60 ms in streaming finalization. The peak 16-row
batch rose from 0.026 ms to 0.083 ms as hashing moved into that batch. This
benchmark excludes rendering and GPU uploads. Run
`cargo test --release -p gana_core --lib benchmark_streaming_texture_finalization -- --ignored --nocapture`.

On the Ryzen 9 7900X, a synthetic painted 257 by 257 field with color,
normal and roughness layers took 11.64 ms in one bake step. Eight rows per
step reduced the largest measured step to 0.37 ms over 96 steps. Final surface
assembly took 0.32 ms in the incremental run. These measurements exclude GPU
uploads and seam calculation. Run
`cargo test --release -p gana_core --lib benchmark_incremental_surface_bakes -- --ignored --nocapture`.
- **B11 · High · Vegetation scale.** [Vegetation placement](../crates/gana_core/src/vegetation.rs) bounds candidates and [density maps](../crates/gana_core/src/vegetation_density.rs) bound samples. [Runtime preparation](../crates/gana_runtime/src/scene_vegetation.rs) limits new chunks. Profile dense forests and regeneration, then partition density data and prioritize visible work. Preserve deterministic placement.
- **B12 · High · Distant scenery.** [HLOD](../crates/gana_runtime/src/world_hlod.rs) and [cross-cell HLOD](../crates/gana_runtime/src/world_hlod_cross.rs) have bounded groups and caches. Existing route evidence covers limited proxy coverage. Test dense multi-level worlds, edit invalidation, cold loads and fallback quality before claiming scalable distance rendering.

## 3. Rendering and memory

- **B13 · Release blocker · Resource eviction.** [Texture device](../crates/gana_runtime/src/gl_texture_device.rs) rejects uploads over its budget and exposes explicit retention. The Windows player now evicts older textures under frame-protected pressure and retains draw-plan meshes. Check lifetime management across scene, shadow, terrain, vegetation, UI and effects. Evict unused resources safely, retain resources in flight and expose pressure diagnostics.
- **B14 · Release blocker · Independent budgets.** [Mesh device](../crates/gana_runtime/src/gl_mesh_device.rs) and [instance device](../crates/gana_runtime/src/gl_instance_device.rs) also have separate budgets. Player shadow and main passes own separate resources. The Windows world preview reports a partial payload estimate. Track aggregate budgets and actual available device memory where supported. Test pressure across all passes and recovery after leaving a dense area.
- **B15 · High · Frame preparation copies.** [Terrain preparation](../crates/gana_runtime/src/scene_terrain.rs) clones the scene when building a frame. The Windows renderer now prepares draw-plan mesh snapshots without copying authoring and simulation collections. A synthetic benchmark covers a metadata-heavy scene. Measure allocations and CPU cost on larger moving scenes; remaining terrain and visibility preparation still require work.
- **B16 · High · Lighting fallback.** [Uniform light selection](../crates/gana_runtime/src/local_light_selection.rs) selects at most four lights per type. [Clustered lighting](../crates/gana_runtime/src/gl_clustered_lights.rs) is a separate path. The Windows player now offers an opt-in clustered path and reports uniform selection loss. Test dense light scenes on supported hardware and qualify the grid and fallback policy.
- **B17 · High · Shadow coverage.** The standalone player uses a local directional shadow map and a 32-texel world grid for its projection and LOD inputs. Stable grid views reuse the map when casters are unchanged. The synthetic projection fixture reused 99,979 of 100,000 views at 0.001-unit steps, versus zero with exact positions. It measures key construction only. In the 300-unit dense scene traversal on RTX 4070, reuse rose from zero to 61 of 180 frames. Shadow CPU median fell from 2.32 ms to 1.39 ms across two captures, while p95 remained near 2.67 ms. These captures do not qualify distant coverage, streamed worlds or dynamic casters. Evaluate cascades and static caching against measured cost. Run `cargo test --release -p gana_player --bin gana_player shadow_grid_reuse_benchmark -- --ignored --nocapture`.
- **B18 · High · GPU measurement.** Payload byte counters omit driver allocation overhead and do not establish total GPU memory. The player supports asynchronous GPU elapsed queries, CPU render submission, wall time, main-thread residency, instrumented upload submission costs and bounded worker queue and execution samples through [frame profiling](standalone-player.md#frame-profiling). Shadow and vegetation passes have separate timestamp intervals. A 180-frame RTX 4070 moving dense scene capture returned 180 shadow samples, with shadow GPU interval p50 0.056 ms and p95 2.452 ms. Intervals can include CPU-induced idle. Compare quality presets on named hardware, measure actual memory pressure and qualify the full frame distributions before closing this item.

An eight-frame Windows release smoke on an RTX 4070 with NVIDIA 621.14 and
an AMD Ryzen 9 7900X returned all eight GPU queries. The tiny synthetic world
reported one loaded cell, 705.4 µs worker execution and 4.0548 ms load latency.
The first captured frame uploaded 216 mesh bytes and 200 instance bytes.
This verifies instrumentation only. The short run and tiny workload cannot
establish a production frame budget. Reproduce with
`cargo test --release -p gana_player --test world world_frame_profile_gpu -- --ignored --nocapture`.

## 4. Gameplay and simulation

- **B19 · High · Graph complexity.** [Graph](../crates/gana_runtime/src/graph.rs) and [graph IO](../crates/gana_runtime/src/graph_io.rs) cap nodes and document bytes. [Entity graph documents](../crates/gana_runtime/src/scene_behavior_graph_document.rs) have their own bounds. Support reusable graphs and explicit execution budgets with actionable diagnostics. Exercise large valid graphs and runaway execution separately.
- **B20 · High · Physics coverage.** [Collider data](../crates/gana_core/src/collider.rs) and [rigid boxes](../crates/gana_runtime/src/scene_rigid_boxes.rs) cover only part of the V1 shape and constraint workflow. Test filtering, queries and constraints consistently across editor, streamed play and export.
- **B21 · High · Animation authoring.** [Animation machine](../crates/gana_runtime/src/animation_machine.rs) exists as a runtime facility. The [character preview](../crates/gana_editor/src/character_preview.rs) does not establish full state machine authoring. Connect locomotion, retargeting, root motion and IK in a packaged character test.
- **B22 · High · Navigation and gameplay integration.** [Navigation behavior host](../crates/gana_runtime/src/navigation_behavior_host.rs) and [play sessions](../crates/gana_runtime/src/session.rs) provide foundations. Verify agents crossing streamed tiles, obstacle updates and reusable interactions with remapped input. Expose diagnostics to authors.
- **B23 · High · Audio and effects residency.** [Audio](../crates/gana_runtime/src/audio.rs) and [particles](../crates/gana_runtime/src/scene_particles.rs) have voice and instance controls. Long playback, device recovery and reusable effects need packaged tests. Budget decoded audio and transient effects independently of source file size.
- **B24 · High · Save and timeline coverage.** [Save storage](../crates/gana_runtime/src/save_game.rs) and [cinematics](../crates/gana_runtime/src/timeline.rs) support bounded documents. The timeline lacks the full animation and audio track workflow in V1. Test migrations, interrupted saves, track playback and restoration of player control.

## 5. Networking and deployment

- **B25 · Release blocker · Dedicated server.** [Server](../crates/gana_runtime/src/multiplayer_server.rs) and [client](../crates/gana_runtime/src/multiplayer_client.rs) libraries do not establish a separately shipped dedicated server. Deliver a headless executable and test authoritative sessions with eight clients under loss, latency and reconnect.
- **B26 · High · Protocol limits.** [Replication](../crates/gana_runtime/src/replication.rs), [fragments](../crates/gana_runtime/src/fragments.rs) and [transport](../crates/gana_runtime/src/transport.rs) bound messages, entities and buffering. Keep hostile traffic bounded while using interest management and incremental replication for large legitimate worlds. Measure bandwidth, backlog and recovery.
- **B27 · Release blocker · Platform parity.** [Player startup](../crates/gana_editor/src/main.rs) and [standalone player](../crates/gana_player/src/world.rs) do not establish native Linux and macOS rendering acceptance. Test packaged launches and reference captures on every declared target.
- **B28 · High · Shipping evidence.** [Export smoke](../crates/gana_editor/src/player_export.rs) uses a small fixture. Test cooking, missing dependencies, licenses and clean machine startup with a representative project and independent runtime.

## 6. Authoring and developer workflow

- **B29 · High · Feature access.** [Editor coverage](editor-coverage-register.md) and the [placement plan](editor-placement-plan.md) map controls. Runtime features can remain inaccessible through normal authoring. Verify asset previews, material graphs, weather, animation and entity graphs through saved and exported workflows.
- **B30 · High · Editor flexibility.** [Dock state](../crates/gana_editor/src/dock.rs) supports specific arrangements. General split and tab layouts, floating and restoration remain acceptance work. Test keyboard access, DPI changes, undo and saved layouts.
- **B31 · High · Team iteration.** [Scene reimport](../crates/gana_editor/src/scene_reimport.rs) has batch and source bounds. [World change history](../crates/gana_runtime/src/world_change_history.rs) has an item cap. Test large batches, independent branch edits, conflicts and reproducible builds. Surface partial failures and preserve work.
- **B32 · High · Interchange coverage.** [Import catalog](../crates/gana_assets/src/project.rs) and [WAV decoder](../crates/gana_assets/src/wav.rs) establish specific formats. Compressed long audio and HDR environments remain V1 gaps. Maintain supported variant and rejection tests, and evaluate additional formats against real workflows.
- **B33 · High · Diagnostics.** [Diagnostics](../crates/gana_runtime/src/diagnostics.rs) and [viewport profiling](../crates/gana_editor/src/viewport_profile.rs) need joined evidence for memory pressure, streaming and frame spikes. Provide actionable reports with budget, owner, source and recovery options.

## 7. Release qualification

- **B34 · Release blocker · Representative workload.** The [reference world](reference-world.md) has useful headless traversal evidence. Its synthetic estimates do not cover process and GPU memory or full interactive frame time. Add dense assets, animation, lighting, audio and multiplayer workloads with cold and warm runs.
- **B35 · Release blocker · Unmeasured limits.** Test at, below and above each meaningful boundary. Classify each as input safety, format capacity, hardware capability, quality setting or implementation limitation. Retain safety checks and replace arbitrary capacity ceilings with scalable storage and bounded working sets.
- **B36 · High · Extension cost.** [Plugin API](../crates/gana_plugin_api) and [workspace](../Cargo.toml) provide extension foundations. Verify optional systems are absent from builds that do not use them, and test an extension against the documented public API.
- **B37 · High · Release evidence.** The [gate catalog](v1-release.json) distinguishes open and unassessed work. Record hardware, target, commands, input sizes, peaks and outcomes. A passing unit test alone does not close a workflow gate.
- **B38 · High · Game UI and input.** The [UI runtime](../crates/gana_runtime/src/ui.rs), [UI storage](../crates/gana_runtime/src/ui_io.rs) and [input mapping](../crates/gana_runtime/src/input.rs) have separate limits and workflows. Test large localized layouts, controller focus and remapping after packaging. Verify text composition and scaling on each supported target.
- **B39 · High · Workspace recovery.** The [editor chrome](../crates/gana_editor/src/editor_chrome.rs) stores project settings separately from local preferences. Project creation, switching, portable paths and interrupted-save recovery still need clean-install acceptance tests.
- **B40 · High · Material authoring.** The [material shader](../crates/gana_runtime/src/material_shader.rs) and property editor do not establish a visual material compiler. Test shared materials, instances, color spaces and validation in the editor and exported runtime.
- **B41 · High · Environment authoring.** [Weather keys](../crates/gana_core/src/weather.rs) are editable and drive Windows cloud coverage, fog and wetness. Precipitation, vegetation wind and water response need integration. Verify matching transitions after export.
- **B42 · High · Reusable gameplay.** [Behavior documents](../crates/gana_runtime/src/scene_behavior_graph_document.rs) and the [editor binding](../crates/gana_editor/src/editor.rs) have different authoring coverage. Test two independently bound entities, live inspection and reusable logic in a packaged interaction.

## Delivery sequence

- **First.** Establish workload fixtures and unified accounting for CPU, GPU, IO and transient allocations. Start with B14, B18, B33 and B34.
- **Second.** Add external cooked asset references and compatibility tests for B01 through B05. Preserve existing scenes and stable IDs.
- **Third.** Page world and terrain data, then qualify streaming and eviction for B06 through B13. Include cancellation and failure recovery.
- **Fourth.** Measure rendering on moving traversal and dense scenes for B15 through B17. Change algorithms only against a baseline.
- **Fifth.** Close gameplay authoring and runtime parity for B19 through B24, B29 through B32 and B38 through B42.
- **Sixth.** Deliver server, platform and packaging workflows for B25 through B28 and verify team and extension paths.
- **Seventh.** Run the boundary corpus and target matrix for B35 through B37. Record evidence in the release catalog and readiness review.

The existing readiness review covers all 29 V1 areas and records specific acceptance work. This sequence supplements those gates. It does not mark any gate verified.

## V1 coverage

The following entries route requirements to audit findings. See the [readiness review](v1-readiness-review.md)
for the corresponding acceptance checks. Requirements can appear in more than one workstream.

- V1-01 and V1-02: B30, B39. Project recovery and editor layout.
- V1-03 through V1-05: B01 through B05, B31, B32. Scene authoring, content and interchange.
- V1-06 through V1-08: B16 through B18, B40, B41. Materials, rendering and environment.
- V1-09 through V1-11: B06 through B15. Terrain, vegetation and world streaming.
- V1-12 through V1-16: B19 through B22, B42. Physics, animation, gameplay, graphs and navigation.
- V1-17 through V1-21: B23, B24, B38. Audio, effects, game UI, cinematics and saves.
- V1-22 through V1-26: B25 through B28, B31, B36, B38. Networking, runtime, tools, teams and input.
- V1-27 through V1-29: B33 through B39. Diagnostics, shipping and accessibility.

Changed-border comparison now advances under a shared coordinate budget.
On a synthetic 1,024-coordinate fixture with 1,000 publications, synchronous
comparison took 6.02 ms total with a 5.8 microsecond p95 call. Budgeted 64-coordinate
steps took 5.47 ms total with a 0.6 microsecond p95 step. Peak times include
OS scheduling noise. The fixture has no resident chunks and excludes GPU work.
Run `cargo test --release -p gana_core --lib benchmark_budgeted_border_comparison -- --ignored --nocapture`.

Seam segment construction now advances under a shared touching-pair budget.
For 256 synthetic tiles over 100 finalizations, synchronous work took 3.28 ms
total with a 36.6 microsecond p95 operation. Steps of 32 pairs took 3.37 ms
total with a 1.3 microsecond p95 operation. Setup alignment, pair validation,
normal baking and GPU work are excluded. Initial per-tile allocation remains
synchronous. Run `cargo test --release -p gana_core --lib benchmark_budgeted_seam_finalization -- --ignored --nocapture`.

Placement and grid alignment now advance under a shared tile-operation budget.
On a synthetic 256-tile fixture over 100 alignments, synchronous setup took
0.831 ms total with a 10.1 microsecond p95 operation. Incremental setup and
16-tile steps took 1.296 ms total with a 1.2 microsecond p95 operation.
Input capture and sorting remain synchronous. Pair validation and baking are
excluded. Run `cargo test --release -p gana_core --lib benchmark_budgeted_seam_alignment -- --ignored --nocapture`.

Seam finalization now allocates neighbor lists on demand. In a synthetic
256-tile fixture over 100 finalizations, p95 initialization fell from 4.5 to
0.2 microseconds. Allocation moves into budgeted pair processing. Total
finalization remained about 3.3 ms in both runs. This excludes alignment and
GPU work. Run `cargo test --release -p gana_core --lib benchmark_budgeted_seam_finalization -- --ignored --nocapture`.

Immutable seam input capture now advances under a shared tile budget. A
changed captured heightfield restarts its group. On the synthetic 256-tile
fixture over 100 runs, eager capture with incremental alignment took 1.534 ms
total with a 1.3 microsecond p95 operation. Capturing 16 tiles per step took
1.576 ms total with a 0.7 microsecond p95 operation. Initial buffer allocation
and sorting remain synchronous. The benchmark excludes pair validation and
normal baking. Run `cargo test --release -p gana_core --lib benchmark_budgeted_seam_alignment -- --ignored --nocapture`.

Incremental tile-ID ordering replaces the final alignment sort. On 256
shuffled tiles over 1,000 alignments, total validation and alignment time
fell from 13.41 ms to 10.23 ms in one release run. The last validation
step fell from 3.0 to 0.1 microseconds p95. Input capture is excluded.
Initial heap and buffer allocation remain synchronous. Run
`cargo test --release -p gana_core --lib benchmark_shuffled_alignment_ordering -- --ignored --nocapture`.

Shared-normal conversion now advances under a tile budget. On a synthetic
256-tile fixture over 100 publications, synchronous conversion took 2.41 ms
total with a 26.6 microsecond p95 operation. Steps of 16 tiles took 2.48 ms
total with a 3.0 microsecond p95 operation. Runtime retains unchanged group
entries during final installation. Global selection scans and changed-entry
installation remain synchronous. Run `cargo test --release -p gana_core --lib benchmark_budgeted_shared_normal_publication -- --ignored --nocapture`.

Unchanged terrain selections now compare cached bindings and height storage
directly. On a synthetic 256-tile fixture over 1,000 refreshes, total time
was 3.89 ms before and 3.30 ms after, with p95 falling from 3.9 to 3.2
microseconds. Selection checks remain linear in selected tiles. Run
`cargo test --release -p gana_runtime --lib benchmark_unchanged_seam_refresh -- --ignored --nocapture`.

B11 density comparison now shares samples and restricts scans to tracked revision regions. In one release run on a 2048 by 2048 mask, 20 local comparisons took 4.7 microseconds total versus 33.3 milliseconds for unrelated snapshots requiring full scans. This synthetic brush fixture excludes copying samples, generation and rendering. Divergent or expired histories still scan the full grid. Run "cargo test --release -p gana_core --lib density_local_comparison_benchmark -- --ignored --nocapture".

B11 selection now caches completed stationary updates and uses a bounded heap for one moving observer. On a synthetic 900-unit radius, 256-chunk fixture, 20 selection recomputations took 19.2 ms before and 2.5 ms after in release mode. Twenty completed cached updates took 0.4 microseconds in the latter run. The fixture excludes surface generation and rendering. Multiple observers retain the existing merge path. Run "cargo test --release -p gana_runtime --lib benchmark_stationary_vegetation_selection -- --ignored --nocapture".

B11 scatter now reuses rolling site rows. A synthetic release run with flat terrain and two species took 5.62 ms before and 3.18 ms after for 200 regions of width 16. Five regions of width 256 took 53.2 ms before and 44.5 ms after. Instance counts matched. Visibility profiling on 200,000 synthetic instances took about 52 ms for 20 passes before changes; a proposed shortcut showed no gain and was discarded. Rendering and GPU costs are excluded. Run the release tests matching benchmark_dense_vegetation_scatter and benchmark_dense_vegetation_visibility with --ignored --nocapture.

B11 dense batch preparation now uses hash-based site validation, conservative sphere rejection and direct transfer of unsplit batch storage. On a synthetic 100,000-instance fixture, ten frustum batches took 135.0 ms before, 110.4 ms with hash validation and 102.8 ms with sphere rejection and storage transfer. Each run retained 537,300 instances across ten batches. This measures CPU batch preparation only. Run "cargo test --release -p gana_runtime --lib benchmark_dense_vegetation_batches -- --ignored --nocapture".

B11 full-scene profiling now records vegetation CPU time and GPU timestamp intervals. An eight-frame reference-scene run on an RTX 4070 reported CPU p50 70.7 us and p95 386.4 us, GPU interval p50 3.1 us and p95 170.0 us, with eight GPU samples. Startup is included and the interval can include GPU idle time during CPU preparation. This small reference scene does not qualify dense forests or other hardware. Capture representative dense scenes and longer runs before closing B11.

B11 dense reference qualification uses a 2-unit spacing and full density. On RTX 4070, 180 frames reached 9,840 tested and 2,432 visible instances, 243,200 instance bytes and 128 loaded chunks. The first settled frame was 63. After reuse of unchanged culled batches, settled CPU p95 fell from 1.593 ms to 0.074 ms across 117 frames. GPU interval p95 was 0.161 ms before and 0.160 ms after. This is a stationary camera on one device. Moving-view and larger-world qualification remain open. Run "cargo test --release -p gana_player --test world dense_vegetation_frame_profile_gpu -- --ignored --nocapture".

B11 moving qualification captures a 300-unit XZ camera traverse over 180 frames. The initial RTX 4070 dense reference capture tested up to 9,866 instances and displayed 2,423. It loaded 138 chunks and returned 180 GPU samples. In the final 60 frames vegetation CPU p95 was 2.063 ms and GPU interval p95 was 0.653 ms. Before the shadow grid change, shadows refreshed every frame and contributed 2.777 ms CPU p95. The later capture reused 61 maps. This is a camera-only scene traversal on one device. Streamed-world routes and larger scenes remain open. Run "cargo test --release -p gana_player --test world moving_vegetation_frame_profile_gpu -- --ignored --nocapture".

## Source marker baseline refresh

The previous baseline predated the terrain, vegetation, virtual texture and
scene outline work. The refreshed counts include explicitly ignored stress
tests and benchmarks, platform gates, importer rejection messages and OpenGL
and Win32 interop. The graphics modules contain unsafe API calls and remain
subject to platform and device validation. Marker counts cannot establish
memory safety or production readiness. Future increases still require review.
The baseline generator now emits guarded categories only, matching the
categories checked by CI.
