# Engineering reform

## Direction

The [particle scale evidence](engineering-evidence/particle-scale.md) records
the removed authoring ceilings and remaining runtime qualification work.

Gana targets realistic, scalable open-world production in Rust. The active program covers the entire developer workflow from source content through authoring, simulation, rendering, packaging and operation. The former V1 scope and its evidence remain available as historical records. Their checklist percentages do not qualify the new goals.

The [engineering dashboard](https://abhisheknaugan.github.io/Gana/engineering.html) tracks the new acceptance goals. The [goal register](engineering-goals.tsv) is the source of truth. The [domain map](engineering-domains.tsv), [integration contracts](engineering-contracts.tsv), [source map](engineering-source-map.tsv) and [limit map](engineering-limit-map.tsv) connect goals to the current code and known named bounds.

Read the [engine reference study](engine-reference-study.md) for the Decima, CRYENGINE, Unreal, Godot and Unity sources and the proposed lessons for Gana. The [finding register](engineering-findings.tsv) tracks concrete investigation candidates.

- Treat world size and total project size as scalable workloads. Partition data, stream it, reclaim residency, use bounded transactions and report hardware pressure. Keep explicit validation for corrupt or hostile input.
- Preserve predictable performance. Measure CPU and GPU frame times, percentiles, peak memory, IO throughput, residency, latency and quality on named hardware and representative scenes. Publish settings and failure cases with results.
- Aim for believable physical materials, atmosphere, terrain, vegetation, water, motion and sound together. Compare rendered reference views and camera paths under calibrated lighting. A still image alone cannot establish runtime quality.
- Expose capabilities through coherent editor workflows and shared runtime contracts. Include selection, undo, save, reload, diagnostics and packaging where applicable.
- Use extension interfaces for formats and devices. Document actual supported formats and conversions, metadata loss, licensing and error handling. Do not mark a format supported from its extension alone.
- Design for different hardware tiers. When resources run short, report pressure and degrade quality deliberately while retaining the underlying content. No engine can promise unbounded physical resources or eliminate every future bottleneck.

## Work programs

| Program | Scope | Integration focus |
| --- | --- | --- |
| World and landscape | Terrain generation, erosion, streamed regions, persistence, vegetation and weather | Editing, collision, navigation, rendering and saves share world identities |
| Image and rendering | Materials, lighting, shadows, water, atmosphere, temporal stability and GPU submission | Editor and runtime render the same authored scene with observable costs |
| Content pipeline | Source import, metadata, cooking, dependency rebuilds, textures and asset catalogs | Stable asset identities survive reimport and packaging |
| Simulation and characters | Physics, animation, navigation, behavior, effects and audio | Gameplay, scene lifetime, collision, animation events and sound interact |
| Multiplayer and runtime | Authority, replication, prediction, scheduling, memory and recovery | Streamed worlds, gameplay and network state share ownership rules |
| Authoring experience | Contextual panels, docking, visual scripting, material and audio editing, game UI | Every exposed action uses the same engine contracts and persists correctly |
| Delivery and measurement | Platform capabilities, plugins, builds, regression corpus and profiling | Reproducible packages, tests and measurements cover complete workflows |

The register contains the individual acceptance goals. These programs are coordinated workstreams. Select focused batches across their dependencies and keep existing working paths usable.

The [scene scale evidence](engineering-evidence/scene-scale.md) records removal
of the old aggregate scene limit and the remaining memory and streaming work.
The [registry fanout evidence](engineering-evidence/registry-fanout.md) covers
large dependency sets in the editable registry and disk index.
The [glTF buffer evidence](engineering-evidence/gltf-buffer-scale.md) records
the expanded buffer path and remaining residency and format constraints.
The [audio scale evidence](engineering-evidence/audio-scene-scale.md) covers
authored scene limits and runtime voice pool growth.
The [animation scale evidence](engineering-evidence/animation-scale.md) covers
dense skeletal clips and event documents.

## Integration starts during construction

1. At design time, name producers, consumers, ownership, identity, serialization, editor entry points and failure behavior. Use the domain contract register as the starting point.
2. While building, connect a thin working path to existing systems immediately. For example, a terrain edit must reach rendering and save data while collision and navigation updates are being developed. Add automated contract tests alongside each connection.
3. Track build and integration evidence independently. A building goal may already have integration evidence. Use integrating when a real cross-system path has evidence and remaining connections are being completed.
4. Before qualification, exercise the complete workflow in the editor and packaged runtime, including reload, cancellation, invalid data and resource pressure where relevant. Capture representative visual and performance results.
5. Finish with cross-system regression, platform and packaging checks. Reserve the final pass for remaining wiring and qualification. Reopen affected goals when evidence becomes stale.

## Import breadth

Plan source families together with their derived products and extensions. The following are coverage areas to assess, with current support verified against the asset importer and tests.

| Family | Examples | Expected use |
| --- | --- | --- |
| Meshes and scenes | glTF, GLB, FBX, USD, OBJ, Alembic | Hierarchies, units, transforms, materials, animation and instancing |
| CAD and geospatial | STEP, IGES, DXF, GeoTIFF, LAS, LAZ | Licensed conversion adapters, coordinate systems and large terrain sources |
| Images and textures | PNG, JPEG, TGA, TIFF, EXR, HDR, DDS, KTX2 | Color spaces, normal maps, high dynamic range, mip and GPU products |
| Sound | WAV, FLAC, Ogg, MP3 | Spatial sources, streaming, loops, channel layout and mixing |
| Video and sequences | MP4, WebM, image sequences | Cinematics, textures and time-aligned playback with codec availability reported |
| Motion and simulation | Skeletal clips, morphs, point caches, OpenVDB | Retargeting, sampled playback, volumes and level-of-detail products |
| Fonts and UI | TTF, OTF, SVG where supported | Shaping, fallback, vector import and localization |
| Authoring data | Height fields, masks, CSV, JSON, structured metadata | Layered terrain, tables, scripts and reproducible procedural inputs |

Each adapter needs representative fixtures, licenses, validation, cancellation, diagnostics and a tested editor-to-runtime path. Large assets should cook in chunks and stream by demand. Import support may be native or provided by an explicitly documented adapter.

## Finding review

Record newly discovered constraints in the finding register with a source, owning goal and validation plan. Move findings from open to investigating as evidence is collected. Resolve only with a report under the engineering evidence directory. Investigate the actual reach of each bound, including callers and alternate paths. The initial findings are candidates for review. They do not establish that every bound is a defect. The named-constant inventory also cannot detect all runtime bottlenecks.

## Qualification and progress

Statuses are planned, building, integrating and verified. A verified goal requires nonempty build, integration and qualification reports under `docs/engineering-evidence/`. Record the revision, commands, environment, workload, measurements, result and limitations. A file existing does not prove its claims. Review evidence and reopen goals after relevant changes.

The qualified percentage counts verified goals divided by all registered goals. It measures the new program and starts at zero until evidence is reviewed. Existing functionality is retained in the code and historical records. The dashboard also shows goals with integration evidence so that work is visible during construction.

## Maintaining the map

Run from the repository root with Rust stable and Git installed.

~~~powershell
rustc --edition 2021 tools/engineering_map.rs -o engineering-map.exe
./engineering-map.exe
./engineering-map.exe --check
~~~

On Unix use an executable path without the Windows extension. Stage newly added source files before regenerating because the source map uses Git's tracked file list. Domain matching uses the first matching rule and is a navigation aid. Review unclassified paths and adjust rules as the architecture evolves. The limit map routes named constants from the existing inventory. Review each limit for purpose and actual reach before changing it. A constant may be a test bound, device constraint or safety guard.

The old [V1 scope](v1-scope.md), [roadmap](roadmap.md) and [progress workflow](progress-workflows.md) retain historical context. The active selection of work follows this program and its evidence.

Windows gameplay now refreshes local reflections for moving session objects
and graph visibility changes. Movement is sampled at 250 ms intervals and
movement-triggered captures are limited to one per second. Existing vegetation resources are
reused. Implicit cubes use shared geometry across editor and runtime rendering.
Native atlas readback and runtime visibility tests cover these paths.
Six-face capture remains synchronous. Multiple probes and representative GPU
timing remain unqualified under R03.

Power-of-two reflection captures now use a separate GPU GGX prefilter
target with 64 directional samples per filtered texel. Sharp and rough
material readbacks and cross-face tests passed. Matching resources are reused
on refresh. Non-power-of-two captures use the next lower power-of-two filtered atlas. Synthetic
synchronized timings are recorded in the reflection evidence. Multiple probes
and representative GPU timing remain unqualified under R03.

Reflection captures now render one face per frame in the Windows editor and player. The player retains the published atlas until a replacement is complete. Filtering advances one mip level per frame after capture. Editor edits restart the candidate after the settling delay. Gameplay faces may reflect different simulation times.

GGX filtering now advances one mip level per editor or player update. The shared capture API also accepts an explicit mip budget for synchronous callers. The finished atlas is published after the final level.

The Windows player alternates published and retired reflection targets. When no other owner retains the retired target, the next refresh reuses its atlas, material program, sky program and terrain preparation cache. The editor retains its terrain preparation cache across capture steps. Changing settings or retaining an old target causes a fresh allocation.

The Windows player refreshes local reflections when scene lighting changes, at most once every two seconds after a completed capture. Each capture freezes its directional and environment lighting across faces. The previous atlas remains available until filtering completes. Local lights and moving geometry can still vary between faces.

Windows reflection captures also snapshot point and spot lights. Changes trigger the same two-second refresh cooldown as global lighting. Each face selects visible lights from the snapshot, while the published atlas stays available. Moving geometry may still differ between faces.

Gameplay reflection captures now retain a scene snapshot and visibility mask across faces. Motion tracking uses the capture-start baseline so changes during capture can trigger a later refresh. Scene snapshots retain shared mesh and terrain storage, with additional scene metadata and object storage during capture.

Runtime visibility now refits dense changes bottom-up and tracks a surface-area cost for the bounding hierarchy. It rebuilds when normalized cost exceeds 1.5 times the original build cost. This is a heuristic, and representative frame-time qualification remains open under R01.

Visibility traversal now accepts fully enclosed BVH subtrees without testing every leaf bound. Invalid bounds remain conservative. Focused classification tests cover inside, intersecting, outside and invalid bounds. Representative R01 timing qualification remains open.

The frustum benchmark also times a linear bounds scan with matching visible batches and checks object IDs against the indexed path. A synthetic Windows release run with 65,536 objects, three moving views and 15 samples measured linear CPU p50 14.159 ms and p95 14.315 ms, indexed p50 8.045 ms and p95 8.501 ms. Cold indexed cost was 31.084 ms. This measures CPU batching only and does not qualify GPU performance.

The runtime batcher now caches world transforms and skips LOD selection for scenes without LOD chains. A Windows release run with 65,536 synthetic objects, three moving views and 15 samples measured full transform resolution p50 4.869 ms and cached p50 0.280 ms. Indexed batching measured p50 2.339 ms and p95 2.417 ms, with a cold cost of 27.495 ms. The linear path measured p50 3.954 ms and p95 15.487 ms. Output IDs and world transforms matched. These are CPU-only measurements and do not qualify R01 on representative content.

Visibility now skips the pose comparison for identical immutable snapshots while rechecking mesh data. Batch construction indexes larger asset catalogs and transfers instance storage. Upload tracking shares unchanged snapshots. A Windows release benchmark with 65,536 synthetic objects and 15 moving-view samples measured indexed batching p50 2.113 ms and p95 2.392 ms, with cold cost 27.423 ms. Tracking 16,900 unchanged instances measured p50 0.046 ms and one changed slot 0.047 ms. CPU-only measurements do not qualify R01 or GPU performance.

[World index scale](engineering-evidence/world-index-scale.md) records removal of fixed index and catalog ceilings, sparse handling of large bounds and the remaining memory and query scaling work.

The [world index evidence](engineering-evidence/world-index-scale.md) also measures hierarchical queries and records buffered index and catalog IO.

The editor now refreshes its cached world export index. The [world index evidence](engineering-evidence/world-index-scale.md) includes sparse refit measurements and remaining rebuild costs.

The [world index evidence](engineering-evidence/world-index-scale.md) records cached scene bounds and a sparse-edit refresh benchmark. Full scene scans and cache memory remain under review.
