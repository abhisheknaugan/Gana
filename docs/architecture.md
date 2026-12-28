# Gana architecture

The current engineering direction and cross-system boundaries are recorded in the [engineering reform](engineering-reform.md) and [integration contracts](engineering-contracts.tsv). The implementation notes below describe the existing foundation.

Weather schedules belong to core scene data and use validated cyclic keys.
The Windows player samples them at noon plus one game hour per real minute.
Cloud coverage, visibility extinction and material wetness use the same sample.
World partitioning retains the schedule in the global scene. Rain, snow and wind
are authored values awaiting precipitation and vegetation simulation bindings.

The optional alpine showcase samples a deterministic world-space ridge field
and basin profile into aligned terrain tiles. Shared coordinates preserve tile
edges. The standard reference fixture remains stable for streaming comparisons.
Scene cloud coverage controls the shared sky shader and persists in format 66.

The asset workflow regression uses checked-in OBJ, MTL and texture sources in a
temporary project. It verifies watcher impact, changed import fingerprints and
dependency relinking across independent registry snapshots. A separate release
benchmark exercises real filesystem operations on 1,000 replicated models.
Shared small dependencies limit its usefulness for production memory estimates.

The asset watcher updates its fixed source baseline during each scan. It retains
only changed candidates, reported IDs and unavailable-file diagnostics alongside
the baseline. Diagnostics and changes are published after a full scan. A cancelled
scan exits without publishing partial results. Filesystem access still occurs for
every registered source on each poll.

Large PNG conversion can emit independently usable RGBA8 tiles and a coordinate
manifest. The offline decoder retains the validated source scan and allocates
RGBA storage one tile at a time. Scene materials still bind individual textures.
Automatic virtual texture assignment in the editor remains open.

Scene lighting owns optional height fog. Density is measured per world unit,
base height is in world coordinates, and falloff controls exponential density
change with height. Zero density skips fog shading. Scene format 65 preserves
these settings while older scenes retain their defaults. The editor uses view
space and camera height to evaluate the same optical depth as the Windows
player's world-space material shader. Fog affects shaded geometry. Sky and
weather composition remain separate qualification work.

The editor and Windows player share the procedural sky shader. The player
uses the validated render camera basis and field of view to orient the sky
without camera translation. The background setting controls the pass, and
exposure is applied before direct sRGB encoding. The shared shader includes
sun and static cloud rendering. Weather integration and matched reference
captures remain open.

The virtual texture compiler produces usage-aware, padded page pyramids and a
checked page table. File-backed sources read individual pages on demand.
The runtime streamer connects these sources to the existing residency cache.
The OpenGL page device owns one texture per physical slot and preserves the
previous GPU allocation on upload failure. Callers must reconcile failed uploads
with the streamer. A physical atlas and page table support opt-in base-color
sampling in the material and directional depth shaders. Each bilinear tap
resolves its own page, including at wrap boundaries. The streamer revision lets
callers reuse tables until mappings change. Each material channel can bind its
own atlas and table, or use an ordinary texture. Atlas usage must match the
channel's color space. The atlas occupies the channel's texture unit and its
table uses units 10 through 14. Prepare all tables before binding surface textures,
then bind each atlas and enable its channel on the material program. Directional
depth samples virtual base color only. `AsyncVirtualTextureStreamer` queues
bounded page reads on a worker and installs completed pages on the calling thread.
Unregistering cancels the registration's queued work and discards late results,
including after ID reuse. An active source read can finish after cancellation.
Dropping the streamer does not wait for IO. Explicit shutdown joins the worker.
The editor can compile selected PNG content into a virtual texture product on a
background worker. Scene records can reference project-relative manifests by mesh,
material slot and channel. The asset resolver validates manifest usage and shares
sources across bindings. Bundle saves copy checked pages and manifests into their
relative paths before publishing the scene. Updates preserve existing products
and reject conflicts. The editor resolves bundle products before project products.
The mesh inspector assigns and removes validated virtual material maps with undo.
The runtime scene registry assigns shared IDs to manifests, validates channel
usage and schedules asynchronous page reads. Opt-in scene rendering binds
registered channels per material range, including base color in depth passes.
The standalone player loads packaged manifests and uses `GlSceneVirtualTextures`
to prime roots, schedule projected requests and upload pages and tables. Atlas
groups share physical slots by tile size and usage. Each texture retains its own
table, allowing multiple channels in one atlas to be sampled together.
After initialization, installs and evictions recompute only the affected page
and its descendants at finer mips. The renderer uploads those table rectangles
with subimage operations. A table is unavailable for binding until every dirty
region succeeds, and failed updates retain their dirty pages for retry. Coarse
pages can still affect large regions. Full table generation remains the reference
path for initialization and validation.
The player can enable render-thread preparation timing for frame captures.
Per-frame counters distinguish physical page payload, table region payload,
evictions and allocated atlas and table storage. They exclude driver overhead.
The request planner budgets the union of visible UV patches per texture,
including fallback ancestors. It increases the mip bias when that union
exceeds its share of the atlas. Individual patches can require additional
coarsening. Profiling reports the number of coarsened textures and the maximum
effective mip bias across patches.
Identical UV demands at the same mip are merged using their maximum projected
coverage. When slots are scarce, the planner assigns useful coarse-page shares
to textures in descending coverage bands and uses stable texture IDs to break
ties. Textures without a share retain their pinned root. Shares use the full
available slot budget, including division remainders.
GPU budgets include atlas layouts and tables. Shadow rendering reuses the same
residency and invalidates its cache when mappings change. The editor uses the
same streamer for visible material bindings and invalidates shadow caches when
residency changes. Its compatibility shaders share the virtual sampling code
with the runtime. A bounded editor worker resolves manifests, primes roots and
builds initial page tables without copying scene geometry. Superseded jobs cancel
between reads and table rows. The render thread installs atlases, roots and tables
over budgeted steps before exposing the new set. A single GL operation may exceed
the byte budget. The bounded preview path remains available while preparing or if
streaming cannot initialize. Production GPU qualification remains open.

The [version-one scope](v1-scope.md) defines the release contract and acceptance gates. Architectural decisions below should be evaluated against that contract. The roadmap and progress catalog track implementation evidence.

Gana is a Rust-first, open-source game engine for realistic open worlds. The editor should be usable by beginners and support complete game creation through visual tools. The runtime must also run independently as a packaged game or dedicated server.

This document describes the intended architecture. The current implementation is tracked in the README and roadmap. Planned systems are not claims of completed features.

Scene organization stores named, nestable folders separately from transform
parenting. Root objects and local lights can belong to folders. The editor
derives Terrain, Lighting and Environment sections from scene data and settings.
Folder metadata is saved in scene format 64 and validated on load. Deleting a
folder preserves its contents and promotes them to the parent or scene root.

The Windows editor owns its custom frame and OpenGL interface. Shared menu
geometry, settings and color conversion live in the editor chrome module.
Scene data and runtime behavior remain independent of the window frame.
Project defaults and local editor preferences are stored separately.
The contextual Details panel shares its row model and hit geometry across
docked, floating and detached inspectors. Scene instance edits use validated
undoable operations. Mesh source metadata is inspected separately. The
[editor UX architecture](editor-ux-architecture.md) records the research,
placement decisions and remaining work. The [placement plan](editor-placement-plan.md) and [coverage register](editor-coverage-register.md) map current capabilities to proposed editor surfaces.
Tool workspaces share the editor chrome layout and reuse the existing property
editors. Scene graph actions execute in the runtime and update the play
snapshot. The sun intensity action is serialized with the graph and bounded
to the scene lighting range.

The runtime `RenderCamera` builds a validated OpenGL perspective projection
and view matrix from an orthonormal camera basis. It can produce matching
terrain, material and ordered world inputs. The Windows editor uses its
projection and view math for the existing viewport. World rendering validates
material and terrain camera agreement before preparing terrain caches.
The camera can also select scene lights using its frustum, with a caller-owned
selector retaining light selection history between frames.
This shared camera contract supports renderer convergence. The editor and
standalone rendering paths still have separate presentation code.
The camera also converts runtime follow poses and cinematic rotations into
render inputs, supports world-origin shifts, and projects points and picking
rays using the same lens. World positions can be converted through a
`WorldOrigin` before building the local camera.
Play sessions can resolve a render camera from the active cinematic or the
configured camera rig. Cinematic cuts retain the authored lens and roll.
The smoothed variant preserves follow history if camera validation fails.

The rigid headless runner samples linear and angular kinetic energy at fixed
ticks. It records the first peak and the largest contributing dynamic body.
The optional energy budget is a scenario-specific limit and excludes potential
energy.
Rigid world distance limits can use one fixed anchor. The solver assigns it
zero inverse mass and leaves its pose and velocity unchanged. Scene-authored
limits also support a solid stationary box as an anchor in play sessions and
rigid previews. Play sessions resolve anchor centers through the scene
hierarchy and shift them with the origin.
Runtime-added play-session limits resolve stationary anchors transactionally.
Removing a limit releases anchors that no remaining limit references.

The standalone player offers a read-only streamed-world preview and a
static streamed gameplay mode. Both use the bounded runtime streamer.
Gameplay waits for residency and installs validated static collision snapshots
transactionally while retaining character, clock, input and trigger state.
Global graph, UI and localization state survive replacement. The collision
rebuild skips global initialization so graph start actions are not replayed.
World export records graph object references and their owning cells in a
bounded index. Gameplay validates the index against the graph and checks each
owner as it loads. Visibility state stays in the graph across eviction.
Rendering filters instances by graph visibility while preserving transforms
and collision. The player bypasses HLOD proxies for graph scenes.
Scene cameras and cinematic timelines are global. Streamed gameplay observes
both the player and the active camera, and retains cinematic playback and graph
marker state across cell changes.
Catalog version 2 includes box collider bounds. Other stateful systems require
separate cell lifecycle integration and are rejected in this mode.
A headless route check uses the runtime traversal verifier. See
[the player guide](standalone-player.md).

## System boundaries

The experimental `SceneRigidBoxes` adapter exposes dynamic velocity, impulse,
force and torque controls through the rigid-box world. Fixed bodies reject
modifications. Forces accumulate until the next successful nonzero simulation
step and are applied across its substeps. A frame without a fixed tick leaves
them queued. Continuous forces must be submitted again for each tick.
Optional step counters report broad-phase candidates and repeated contact solves.
Experimental rigid bodies also have symmetric collision masks. Explicit filtered
ray and sphere queries select membership groups independently of pair masks.
Box overlap queries return oriented contacts and multi-hit rays return distance-
ordered results with deterministic ID tie breaking.
Sphere and linear box sweeps also accept explicit membership masks.
Rigid previews can shift their local origin atomically, including interpolation
history. Other runtime systems still require separate coordination.
The preview can update a `WorldOrigin` together with its bodies, rejecting shifts
that cannot be represented exactly in local coordinates.

| Area | Responsibilities |
| --- | --- |
| Editor | Viewport, scene editing, hierarchy, inspector, asset browser, terrain, material, animation, visual scripting, UI and cinematic editors, profiler |
| Runtime | Scene lifecycle, rendering, physics, animation, audio, navigation, AI, visual graphs, effects, UI and optional networking |
| World and content | Asset conversion and caching, prefabs, world partitioning, streaming, terrain, vegetation, level of detail and persistent changes |
| Core | Application lifecycle, time, task scheduling, data ownership, events, serialization, diagnostics and extension interfaces |
| Platform | Windows, input, files, threads, GPU and audio device access; validate Linux and macOS support as the engine grows |
| Development infrastructure | Cargo workspace, automated checks, tests, benchmarks, documentation, releases and license tracking |

The editor uses runtime APIs to preview scenes and changes. Exported games use the same runtime APIs without depending on editor UI code. World and content systems provide data to runtime systems through explicit interfaces.

## Technical decisions

- Use Rust for engine-owned systems. Evaluate native libraries through narrow interfaces when they save work and meet the project's needs.
- Use versioned scene, asset and save formats with stable identifiers. Keep source assets separate from runtime-ready converted assets.
- Separate frame rendering from fixed simulation updates. Define ownership and synchronization for work crossing threads, bound queues and test shutdown.
- Make visual graphs typed and validated. Support events, variables, conditions, functions, reusable graphs, debugging and runtime execution.
- Start with a rasterized renderer and scalable quality settings. Evaluate `wgpu` for Vulkan and Direct3D 12 using the [backend evaluation plan](engineering-evidence/graphics-backend-evaluation.md). Add advanced lighting or ray tracing when measurements justify them.
- Stream world regions and assets with explicit memory budgets. Support level of detail, visibility culling and instancing. Measure stalls during traversal.
- Keep networking optional and define server authority, replication and prediction separately from local simulation.
- Keep editor controls sparse and discoverable. Use black backgrounds, white text, clear focus, undo and contextual panels. Avoid gradients. Preserve natural scene colors.

## Current viewport implementation

The first Windows editor uses Win32 and the system OpenGL interface through a small native boundary. This dependency-free prototype makes camera, picking and editing behavior testable on the local machine. Its fixed-function drawing is limited to simple geometry and is unsuitable for the planned production renderer.

Keep rendering separate from scene editing and shared scene data. Evaluate a modern graphics backend against representative workloads before replacing the prototype. The current editor is Windows-only and does not yet use a standalone runtime.

## Runtime GPU compositing primitives

The runtime exposes an OpenGL RGBA16F color and depth target, a fullscreen tone mapper and `GlSceneRenderer` for visible static mesh batches. The renderer uploads and retains scene mesh buffers, manages instance buffers, resolves material slots and binds texture maps through the shared material shader. `GlSceneRenderer::render_culled` accepts one `GlSceneView` containing the material frame and instance limit. It derives both the LOD camera and OpenGL frustum from that same frame, then uses a persistent LOD-aware batcher to report visibility work and submit surviving batches.

The batcher caches a world-space bounds hierarchy for static meshes. Each object bound includes every LOD, so the hierarchy cannot reject a visible selected LOD. Sparse transform changes refit affected ancestors; changes to mesh bounds, LOD chains, terrain membership or object layout rebuild the hierarchy. Large edits and periodic refits also rebuild it. The same frustum and unchanged scene reuse an immutable candidate snapshot. Candidates receive a final selected-mesh bounds test. Stats distinguish hierarchy rejection from selected-bounds rejection. Invalid hierarchy construction falls back to testing every eligible object. This is CPU culling; terrain and editor geometry remain on separate paths, and GPU-driven culling remains open.

Callers still own target binding, target clearing and scene texture retention. `GlTextureDevice::retain_scene` releases unused scene textures when the device is dedicated to scene rendering; shared devices must retain the union of every consumer's live texture keys. These runtime building blocks are not wired into the editor viewport or exported player. The Windows editor's existing viewport keeps its separate compatibility-profile HDR, bloom, anti-aliasing and composite path until the renderer is shared deliberately. Run `cargo run -p gana_editor -- --runtime-tone-map-smoke-test` on Windows to resize the HDR target, compare spatial and multi-exposure compositor samples with the CPU reference, compare shader sRGB encoding with actual sRGB framebuffer conversion, and render three visible instances from a four-object, two-material scene through `GlSceneRenderer::render_culled`, RGBA16F storage and tone mapping. It checks both emissive-texture samples against CPU references, confirms two draw calls submit six triangles, verifies a repeated frame reuses the cached mesh and produces identical pixels, and confirms mesh, instance and unused texture resources can be released. The compositor state check covers color mask, program, VAO, texture, depth, blend, scissor, stencil, cull and rasterizer-discard state. A 24-draw GPU timer sample is diagnostic, not a performance budget. This verifies the tested building blocks together, not editor/player renderer parity or broad production-scene coverage.

## Editor docking

The editor owns a dock layout separate from scene data. A shared geometry calculation supplies the viewport and panel bounds to rendering, picking, tooltips and input. The first layout moves the Scene and Inspector together between the two sides and can hide the dock. The dock width can be resized and its position, width and visibility are saved separately from scene data. Scene and Inspector have separate visibility flags, saved in version 2 of the layout file. Version 1 layouts load with both panels visible. Inspector can dock on the opposite side from Scene. Version 3 saves the inspector side, and older layouts load into the shared dock. Both sides share a width setting. If the window cannot fit two docks and the minimum viewport, the layout temporarily uses the shared dock. The Inspector can also float over the viewport within the editor window. Version 4 stores its position. The floating rectangle is clamped to the workspace when the window changes size. Version 5 adds a detached Inspector state and native window bounds. The owned Win32 window has its own OpenGL context and draws from the same editor state. Closing it returns Inspector to the shared dock. Saved bounds outside the virtual desktop fall back to Windows placement.

## Scene hierarchy

Objects have nonzero, scene-local IDs and an optional parent ID. The core validates missing parents, duplicate IDs and cycles. Parent-first traversal composes affine transforms, preserving shear from rotated, nonuniformly scaled parents. Rendering and picking use the same world transforms.

Reparenting in the editor preserves the world pose by default. The core computes the new local transform from the inverse parent world transform. It rejects singular parents, shear and transforms that cannot be represented accurately as local position, Euler rotation and scale. Failed operations leave the scene unchanged. Explicit keep-local commands remain available. The scene format reads version 1 with IDs assigned in file order.

## Static assets

Static OBJ conversion builds the same validated mesh representation as glTF. It triangulates simple polygons, generates normals for smoothing groups and reads a bounded subset of MTL factors and PNG, JPEG, TGA or BMP diffuse, emissive, tangent normal, roughness and metallic maps. Separate roughness and metallic maps are packed into linear green and blue channels when their dimensions match. The norm extension is explicit and height maps remain unsupported. Compatibility inspection reports omitted geometry and material features. The project registry indexes OBJ libraries and their texture dependencies alongside glTF sources. OBJ conversion uses a separate versioned cache key and an immutable snapshot of its source and dependencies.

The texture importer accepts images up to 8 MB and 1024 pixels per side. TGA supports noninterleaved indexed, grayscale and true-color images with optional RLE. BMP supports uncompressed indexed, RGB and bitfield images with top-down or bottom-up rows. JPEG supports grayscale and RGB through the vendored image-rs jpeg-decoder 0.3.2 at commit eb2d7c0f6a2d0298aba7a7f8b9ca1440353e8f8c. Its MIT and Apache licenses are in vendor/jpeg-decoder. The local manifest disables the optional Rayon dependency. glTF accepts PNG and JPEG from files, base64 data URIs and buffer views, with MIME and content validation. Terrain images retain the 256 pixel per side limit.

Scene format 29 stores optional linear RGB emission factors on materials. Older scenes default to zero emission. Mesh content hashes, prefab overrides, render batch keys and the import cache account for emission. Emission adds surface radiance in the preview and does not provide indirect lighting.

Scene format 30 and import cache version 6 preserve emissive and occlusion texture bindings per material. Both use UV set zero. Emissive RGB is decoded from sRGB and multiplied by the linear factor. Occlusion uses the red channel and strength to attenuate the preview's indirect lighting. Mesh hashes, generated LODs and HLOD proxies preserve these bindings.

Scene format 31 stores linear sky and ground colors, reflection strength and the sky background toggle. Older scenes use the original neutral environment. The Windows PBR preview samples an analytic world-oriented hemisphere for diffuse and roughness-dependent specular lighting. An optional camera-oriented background displays the same colors. This is a procedural approximation without local reflections, image-based lighting or scene geometry in reflections.

The Windows viewport can render the world into an RGBA16F target, extract highlights, blur them at half resolution and composite them with a highlight-preserving tone curve. Editor panels and scene UI are drawn afterward. If the required OpenGL resources cannot be created, rendering falls back to the direct preview. Scene format 32 stores the bloom enable flag, linear highlight threshold and strength. Version 33 adds FXAA quality and internal render scale. The viewport renders at the selected internal size and composites at native window resolution before drawing UI. FXAA can run with bloom disabled, in which case the renderer allocates only the scene target and depth buffer. The direct path remains available at full scale with bloom and FXAA off. Older scenes use the original bloom defaults. World partitioning keeps these settings in the global scene. Bloom is a viewport effect and does not illuminate nearby geometry.

Prefabs store one hierarchy in a separate file using the scene serializer. Capture resets the root transform and retains child local transforms. Linked instances store template IDs, scene IDs and hashes of the last applied name, transform, mesh, material and box collider. Scene format version 21 persists colliders, optional body settings and these links. Older scenes remain readable. Sync updates unchanged properties and preserves local overrides. Root transforms always control placement. Applying overrides retains template IDs and rejects stale source files. Structural changes and reparented members require a new instance. Nested prefab links remain unsupported.

The Windows editor checks linked file modification times and sizes every two seconds while idle. Updates for each file are applied together with scene undo. Missing or invalid files leave existing instances intact. Automatic sync can be disabled for the session. File writes require explicit confirmation and cannot be undone through scene undo.

The asset crate also provides a versioned project-relative registry with persistent numeric IDs, explicit source moves, dependency validation and reverse impact queries. A glTF indexing operation records declared local files, including unavailable dependencies, without changing the registry on invalid input. Registry files use bounded decoding and atomic replacement. The editor catalog can focus a model for explicit registry indexing. Registry files can be loaded and saved through command search. A file impact command reports transitive dependents for indexed paths inside the selected project. Saving to the current file checks for external changes and offers Save As on conflict. Single-model indexing runs synchronously on request. Index all project models runs on a worker with progress and cancellation. Successful models are staged until the batch finishes, while failed models retain their previous records. Cancellation discards the staged result after the current file operation returns. An opt-in metadata watcher polls registered files in a worker. It compares size and modification time, requires two matching changed observations, and coalesces IDs until reviewed. Registry changes refresh the watch list. The editor reports transitive impact. Unregistered files and same-size edits with unchanged timestamps can be missed. An explicit scene reimport command resolves affected indexed models to scene source links, imports in a worker with progress and applies validated results with undo. Changed group members also identify ancestor HLOD proxies for an optional rebuild from original geometry. Automatic rebuilds remain open. Callers must validate filesystem access when resolving registry paths.

The project catalog scans a user-selected folder for glTF and GLB source files without importing them. It stores sorted relative paths and file sizes, skips symbolic links and limits traversal. Converted scene assets remain separate from this read-only index.

Scene format version 11 adds per-material packed metallic-roughness texture bindings. The preview samples the linear green and blue channels respectively, multiplying the material factors. Older scenes retain their existing content IDs when no packed map is present. The conversion cache version changes with the mesh representation.

Scenes can store a scene-local source ID and path alongside an embedded mesh. The source ID stays stable when the mesh content ID changes. Reimport validates the replacement before updating all instances together. One source owns each mesh ID within a scene; identical content from a different path must use the existing asset. Source paths are optional provenance and may need relinking on another machine. The editor currently refreshes on request. The optional project watcher can identify linked scene sources for explicit reimport.

The asset importer converts glTF geometry into shared, validated triangle meshes. Scene objects reference a content ID, and scene files embed the mesh data once per asset. Material slots, UV coordinates and decoded textures are stored with the mesh. Normal maps reference texture slots with a per-material scale. Imported vertex normals are stored with the mesh and transformed by the inverse transpose when node transforms are baked. Face normals are generated for missing vertex normals. Objects can override material factors with a single material. The Windows preview caches uploaded textures by asset and texture slot and releases them when the asset leaves the scene. Older scene formats remain readable. This keeps early projects portable while an external asset database and conversion cache are developed.

Scene format version 9 stores a validated directional light, ambient brightness, shadow enable state and shadow quality. Version 8 retains its lighting values and uses default shadow settings. Earlier scenes use defaults. The direction points toward the light in world space and is transformed into view space for the Windows preview, so orbiting the camera preserves the light direction.

The preview uses a GLSL compatibility shader with GGX distribution, height-correlated Smith visibility and Schlick Fresnel for direct metallic-roughness lighting. Base-color textures are decoded from sRGB. The preview approximates ambient light with a world-oriented sky and ground hemisphere. Roughness blends the reflected direction toward the hemisphere average. Vertex normals are interpolated and normalized per fragment. Normal maps derive a tangent frame from screen-space position and UV derivatives. Imported tangents are not yet used. Meshes without vertex normals use generated face normals. The basic fixed-function preview remains available if shader initialization fails and does not reflect scene lighting settings.

The Windows preview uses three directional depth maps for camera-space distances up to 12, 45 and 180 units. Adjacent slices overlap by 10% and the last fades out. Light-space projections use stable sphere sizes and texel-snapped centers. Caster depths include offscreen objects overlapping each slice. Low, medium and high use 512, 1024 and 2048 pixels per side per map. Four bilinearly weighted depth comparisons soften edges. Bias scales with each cascade's depth range and texel size. Framebuffer allocation failure falls back to a single scene-fitted map, or disables shadows if that also fails. The grid receives a transparent overlay. Bias artifacts remain possible. The standalone renderer and physically based lighting remain open.

The JSON parser is vendored from [json-rust](https://github.com/maciejhirsz/json-rust) at commit `0775592d339002ab148185264970c2a6e30b5d37`. Its MIT and Apache license files are in `vendor/json`. The local manifest suppresses warnings from the unchanged upstream source. PNG decompression uses vendored [miniz_oxide](https://github.com/Frommi/miniz_oxide) 0.8.9 and [adler2](https://github.com/oyvindln/adler2) at commit `89a031a0f42eeff31c70dc598b398cbf31f1680f`. License files are included under `vendor`. Local manifests use path dependencies for offline builds. The importer follows the [Khronos glTF 2.0 specification](https://registry.khronos.org/glTF/specs/2.0/glTF-2.0.html).

## Local import cache

The glTF conversion path snapshots declared external buffers and images inside the model folder. The cache key includes the importer version, source name and extension, source fingerprint and sorted dependency fingerprints. Products contain validated binary mesh data and a checksum. Cache failures fall back to conversion. The Windows editor stores products under the user's local Gana cache.

Fingerprints use two seeded XXH64 passes for speed. They detect ordinary changes and corruption and are not an authentication boundary. The SHA-256 cache key hashes the manifest of fingerprints. Cached products are rebuilt when validation fails. Source files and scene-embedded meshes remain independent. Scene mesh IDs still describe content, so edits can change IDs. Scene source IDs remain separate from project registry IDs. Automatic reimport remains future work.

## Development sequence

| Level | Deliverable |
| --- | --- |
| 1 | Native window, viewport, camera, grid, cube, input, timing and diagnostics |
| 2 | Selection, transforms, hierarchy, inspector, snapping, undo and scene save/load |
| 3 | Asset import, identifiers, browser, materials, prefabs and conversion |
| 4 | Lighting, shadows, physically based materials, visibility, instancing and scalable rendering |
| 5 | Heightmap terrain, sculpting, painting, vegetation, roads and water |
| 6 | Play mode, input mapping, cameras, fixed-step physics, collision and character movement |
| 7 | Visual scripting with validation, debugging and reusable graphs |
| 8 | World partitioning, background streaming, level of detail and persistent world changes |
| 9 | Skeletal animation, blending, state machines, inverse kinematics and retargeting |
| 10 | Navigation, pathfinding, perception, behavior tools and crowds |
| 11 | Spatial audio, mixing, particles, decals, weather and atmosphere |
| 12 | UI designer, cinematics, localization, packaging, templates and plugin SDK |
| 13 | Optional multiplayer, dedicated servers, replication, prediction and network debugging |
| 14 | Advanced rendering and optimization based on measured bottlenecks |
| 15 | Platform validation, migrations, stress tests, releases and production documentation |

The first editor milestone covers levels 1 and 2. Demonstrate it by opening the editor, navigating a 3D scene, editing a cube and saving and reopening the scene. Profiling, tests and documentation begin at level 1 and continue throughout development.

## Upstream components

Jolt Physics is a physics candidate. Terrain3D provides terrain techniques and editor references. Effekseer provides particle authoring and playback. Godot Voxel is an optional reference for volumetric terrain. Recast and Detour are navigation candidates. Review licenses, native dependencies, maintenance and performance before choosing an integration. Record attribution and upstream revisions for reused code.

## Change control

Keep the agreed goals and deliverables intact. Record decisions when a technical constraint or benchmark calls for a change in implementation. Describe the evidence, affected modules and migration work. Keep incomplete features and unresolved risks visible in the roadmap.

## Static mesh simplification

The core can generate a lower-detail static mesh using deterministic spatial vertex clustering. It retains boundary vertices, material boundaries and coincident split vertices, preserves material and texture bindings, and rejects flipped surviving faces. Grid resolution controls the tradeoff. It does not guarantee manifold topology, silhouette quality or a requested triangle count. Review generated geometry before shipping. Textures are copied into each mesh for now. Run the core's `lod_benchmark` example in release mode to measure generation cost.

Scene format 13 stores up to eight distance thresholds per base mesh. The Windows preview selects an asset using camera distance to the transformed base bounds center. Picking and shadow maps retain the base geometry for stable editing and shadow cache reuse. Prefabs carry referenced LOD assets and chains. Reimporting a changed source removes chains referencing its old content ID so they can be regenerated. The preview retains the previous level within a 10% distance band to reduce switching near a threshold. Standalone runtime integration and cross-fading remain open.

## Viewport visibility

The Windows preview tests transformed mesh bounds against six camera planes before drawing. The test uses projected box extents and retains uncertain results. The selected LOD supplies the bounds. Shadow rendering still considers all scene objects, including off-screen shadow casters. The viewport label shows the number of objects remaining after culling. GPU-driven culling remains open.

The viewport caches a world-space bounds hierarchy. Each leaf includes bounds for every LOD of the object. Small transform changes refit affected bounds and ancestors. Mesh or chain changes, large edits and every 64 refits rebuild the hierarchy. A failed build falls back to linear testing. The cache compares scene transforms each frame and remains an editor prototype.

The runtime's manual frustum benchmark is `cargo run --release -p gana_runtime --example frustum_cull_bench -- --side 100 --samples 31 --view moving`. Use `--view stationary` to reuse the same frustum. The benchmark compares CPU batch-build p50/p95 with and without culling on a synthetic grid and emits a `GANA_FRUSTUM_PROFILE` JSON record. It reports cold index and batch cost separately from warmed samples, plus hierarchy and selected-bounds rejections. GPU time is null because the benchmark exercises CPU selection only.

Before the hierarchy, one local Windows release run of linear culling rejected 7,500 of 10,000 objects but raised CPU batch-build p50 from 1.328 ms to 1.445 ms. With the hierarchy, one stationary run measured 1.518 ms unculled and 0.964 ms indexed; a moving-view run measured 1.393 ms unculled and 1.205 ms indexed. These warmed, synthetic results exclude initial index construction and GPU work. They do not establish a production budget or large-world scalability; repeat on representative scenes and target hardware.

The editor also builds a conservative 64x36 screen-depth grid from up to eight large opaque built-in cubes. It marks cells only when all four cell corners lie inside a projected face with a pixel margin. A candidate is removed only when every covered cell has a nearer depth bound. Near-plane crossings, selected objects, terrain and uncertain projections remain visible. Imported meshes can be occludees but never occluders. Shadow passes remain independent. Play and exported player views currently bypass this editor optimization.

The diagnostics overlay reports the culled count. Run `--occlusion-smoke-test` to compare world pixels with culling on and off for straight and rotated walls. The top status label is excluded because its object count changes. Run `--occlusion-bench` for a synchronized release comparison. Use `--no-occlusion` with the editor or `--viewport-profile` to disable the optimization for comparison.

A local NVIDIA OpenGL 4.6 Windows release run with 100 cubes behind a wall measured 1.100 ms synchronized median with culling off and 0.725 ms on over 24 frames each. The rotated wall retained 40 partly visible objects and changed zero compared world pixels. The synthetic result depends on scene layout. Open scenes can incur CPU overhead and need separate measurement.

## Cached mesh submission

The Windows preview uploads indexed static vertex and element buffers and reuses them by mesh content ID. Vertices with distinct face normals stay separate. Material runs retain their original order. The cache has a 128 MiB buffer budget and evicts least recently used buffers. Unsupported drivers, allocation failures and unavailable shaders retain the immediate drawing path. The individual preview path submits each object separately. Shadow map submission still uses the original path.

The Windows `--buffer-bench` mode compares full preview frames with indexed and immediate submission. It synchronizes the GPU before and after each sample. The synthetic scene has 64 instances of a 1,152-triangle grid, with shadows disabled. One release run on the development PC with NVIDIA OpenGL 4.6 measured 0.442 ms indexed and 7.284 ms immediate median over 15 frames per mode. This is a short, scene-specific measurement. It excludes initial buffer upload and does not predict production performance.

## Instanced preview

The Windows preview groups visible imported meshes by the selected LOD asset. Groups share material runs and submit model and inverse-transpose normal matrices as per-instance attributes. Selected objects, object material overrides and unsupported drivers use the individual path. The shadow pass separately batches repeated base meshes, including selected and offscreen objects. It uses indexed drawing for remaining imported meshes and falls back to immediate drawing when needed. Groups are limited to 65,535 instances per draw batch. The separate instanced shader uses the same fragment shading as the individual preview.

Run `cargo run -p gana_editor -- --instancing-smoke-test` to compare a textured, rotated and nonuniformly scaled scene against individual rendering. Run `cargo run --release -p gana_editor -- --instancing-bench` for a synthetic 1,024-object comparison. A short NVIDIA OpenGL 4.6 run measured 0.764 ms instanced and 2.760 ms individual median across 15 GPU-synchronized preview frames with shadows disabled. Results depend on hardware and scene content.

Instance buffers are cached by mesh and batch number with a 32 MiB GPU budget. Unchanged transforms reuse the buffer. Small contiguous changes update only the affected ranges; larger changes replace the buffer contents. The cache also stores CPU transform copies. The smoke test checks both reuse and a moved instance against individual rendering, with and without shadows.

Two release benchmark runs after caching measured 0.878 and 0.841 ms instanced versus 3.400 and 3.531 ms individual median. These short synthetic runs include preview overhead and GPU synchronization. They do not measure a production world.


## Shadow submission

Directional shadow maps remain cached until their geometry or fitted projection changes. When it rebuilds, repeated imported base meshes share a depth-only instanced draw. Shadow and viewport instance buffers have separate cache keys. Material overrides do not affect the current opaque depth pass. Shadow casters are not limited to the camera frustum, since offscreen objects can cast visible shadows.

Run `cargo run -p gana_editor -- --shadow-buffer-smoke-test` on Windows to compare against immediate rendering. Run `cargo run --release -p gana_editor -- --shadow-buffer-bench` to measure synchronized shadow rebuilds on 1,024 repeated grid meshes. Two local NVIDIA OpenGL 4.6 runs measured 0.402 and 0.345 ms instanced versus 10.058 and 9.066 ms immediate median. These synthetic measurements exclude initial uploads from the sampled iterations and do not predict large-world performance. The preview uses three cascades when available and base mesh geometry.

Shadow fitting projects each transformed box using its center and axis extents. The test compares this result with all eight corners, including shear and reflections.

Run `cargo run -p gana_editor -- --cascade-smoke-test` on Windows to verify visible shadows at three distances. Shadow rebuild benchmarks now include all cascades.

The cascade cache records input hits, projection fits and map rebuilds. Run `cargo run --release -p gana_editor -- --cascade-bench` on Windows to compare stationary and moving camera frames. One local NVIDIA OpenGL 4.6 run on 1,024 repeated grid meshes measured 0.671 ms stationary and 1.546 ms moving median across 15 GPU-synchronized frames. Stationary frames reused all maps; moving frames rebuilt all three. This synthetic result includes editor rendering and does not establish production world performance.

Run `cargo run -p gana_editor -- --pbr-smoke-test` on Windows to compare roughness and metallic changes on a smooth mesh. The preview clamps roughness and output to the display range. It does not yet provide HDR tone mapping or image-based lighting.

The preview caches material and light uniforms per shader program and shadow texture bindings per context. Shadow texture release invalidates the binding cache. Run `--uniform-smoke-test` to compare cached and forced uploads across camera and quality changes. Run `--uniform-bench` in release mode for a synthetic individual-draw comparison. One local run measured 2.739 ms cached and 3.113 ms forced median across 15 synchronized frames.

Scene format 14 stores exposure in EV from -8 to 8. Earlier scenes default to 0 EV. The preview applies exposure to linear lighting and compresses highlights above a fixed knee before sRGB output. This is a display approximation, with no HDR render target or automatic exposure yet.

The hemisphere is an analytic preview approximation. Image-based lighting, reflection probes and authored environment maps remain open. Run `--environment-smoke-test` to check camera-orbit consistency.

Scene format 15 adds up to four unshadowed point lights in world space. Each has RGB color, intensity and radius. The preview transforms positions to view space and evaluates the same metallic-roughness BRDF as the directional light, with smooth radius falloff and inverse-square attenuation. Earlier scenes have no point lights. Light positions are independent of scene objects. Clustered lighting and point-light shadows remain open.

The selected point light displays a viewport radius guide. Run `cargo run --release -p gana_editor -- --local-light-bench` for a synchronized synthetic comparison of zero, one and four lights. One local run measured 0.523, 0.517 and 0.512 ms median. The grid scene covers little screen area with local lighting, so these values do not establish worst-case cost.

Scene format 16 adds up to four validated spot lights alongside point lights. Direction is stored in world space and normalized for preview shading. Inner and outer angles are half angles in degrees. The Windows shader evaluates a smooth cone falloff and the same distance attenuation and material response as point lights. Spot shadows and the standalone runtime remain open.

## Preview local light selection

Scenes store up to 4096 point lights and 4096 spot lights. Each frame the Windows preview conservatively tests influence spheres against the camera frustum and selects at most four lights of each type. Selection uses intensity, color, radius and camera distance, with a 10% priority bonus for previously selected indices. Spot cones use their enclosing sphere for this test. The focused light takes priority when its influence intersects the view and it has nonzero brightness. The selection uses fixed-size storage and linear scanning. The preview can omit overlapping lights beyond its uniform budget. Production clustered lighting and local shadows remain open. Run the release test `light_selection_benchmark` to measure selection on 4096 lights.

## Editable heightfields

Scene format 19 stores heightfield samples, optional normalized paint weights and embedded layer images alongside the generated mesh content ID. Formats 17 and 18 remain readable. Loading and saving validate that the mesh matches the heightfield. Older scenes load without terrain metadata. Heightfields use centered local XZ coordinates and Y heights. Meshes contain smooth finite-difference normals. Editing creates a new mesh for the selected instance, keeping shared instances unchanged. Undo snapshots share height data until modified. Layer color images repeat four times by default and can be set to 1 through 16 repeats. They are blended into a 256 by 256 preview texture. Source images and weight data are retained for editing. Normal and roughness layers and GPU layer blending remain open.

Ray picking clips to the XZ grid and traverses crossed cells. The preview currently rebuilds the full mesh per brush stamp. Chunked updates, terrain LOD, collision and runtime streaming remain open. Binary PGM import accepts 8-bit and 16-bit samples. Gana comments preserve spacing and height range on export, with 16-bit quantization.

## Terrain surface queries

World-space terrain rays use the heightfield triangle intersection and transform face normals with the inverse transpose. Directions are normalized in world space, so hit distances remain in world units under nonuniform scale. Singular terrain transforms are skipped. The editor uses these queries for placement. Rigid body collision and character movement remain open.

## Terrain chunk geometry

The core can partition a heightfield into power-of-two cell tiles and generate local geometry at multiple sampling levels. Tiles share edge sample positions at matching detail levels and include downward skirts for mixed detail boundaries. Edit bounds include a one-sample margin for neighboring normals. Distance selection has a 10% hysteresis band. The Windows preview still renders the full terrain mesh. Tile caching, GPU submission and world streaming remain to be integrated.

The CPU tile cache retains nearby chunks, rebuilds changed LODs and invalidates neighboring tiles after edits. The cache uses local XZ distance and a 10% retention band. It does not yet submit tiles to the viewport or stream them from disk.

## Procedural terrain

Seeded fractal value noise replaces height samples while preserving paint and layer data. The core accepts amplitude, wavelength, octave count and persistence. The editor uses default settings and a session seed. Terrain generation creates a new mesh for the selected instance and supports undo.

## Terrain paths

The heightfield can grade a corridor along a local-space polyline. Heights interpolate between control points and blend into the surrounding terrain across a shoulder. The editor captures up to 64 points on the selected terrain and applies the result as one undoable edit. Road meshes and intersections remain open.

## Planar water

The core provides a unit water plane with a one-unit local volume below it. Its mesh content ID identifies water instances, so ordinary scene and prefab transforms preserve the surface without a format change. Material overrides do not change this identity. World-space queries return the surface point, normal and perpendicular depth. The water mesh retains its blue base material. Refraction, reflections and water simulation remain open.

## Runtime foundation

The separate gana_runtime crate depends on core scene data and has no editor dependency. Its fixed-step clock bounds catch-up work, reports discarded elapsed time and provides a fractional interpolation remainder. Invalid frame times and tick overflow leave the clock unchanged. `InputMap` accepts platform-provided key IDs, device-scoped button IDs and analog movement sticks; action press edges are retained until a simulation tick, and removing a device releases its held buttons and stick. The character controller supports terrain and box colliders, gravity, jumping, slope limits and small steps. Rigid bodies and mesh collisions remain open. Run `cargo run -p gana_runtime --example walk` for a headless simulation.

PlaySession owns a snapshot of the scene, a fixed clock and a terrain character. It interpolates the camera position between simulation ticks. Pausing resets accumulated time and clears held input. A paused session can advance one tick. The Windows editor uses the session for terrain walking and restores its camera on stop.

The runtime camera rig supports first-person and third-person poses. Third-person follow distance is shortened by terrain and box ray hits with configurable padding. Triggers are ignored. Play sessions use cached terrain transforms and current dynamic box positions. Mesh obstruction and authored cinematic cameras remain open.

## Runtime box queries

CollisionWorld syncs object-local boxes to scene transforms. A sorted X sweep filters candidate trigger pairs, followed by separating-axis tests for transformed boxes, including sheared hierarchies. Sync returns deterministic enter and exit events. Ray queries use local slabs and transform normals back to world space. Invalid syncs leave the previous world intact. Scene boxes can be authored in the editor and saved with prefabs. Swept axis-aligned boxes query transformed colliders, and the character slides against box walls and lands on box surfaces. General shape casts, rigid bodies and contact solving remain open.

Run cargo test --release -p gana_runtime collision_broadphase_benchmark -- --ignored --nocapture for a synthetic benchmark. One local run averaged 1.30 ms per sync of 4096 separated box triggers over 20 iterations. Dense overlaps and moving hierarchies have different costs.

## Translational box dynamics

BoxDynamics advances world-axis-aligned translating boxes against a separate static CollisionWorld. It applies gravity, swept static contacts, restitution and friction. Dynamic pairs use a sorted X sweep and discrete contact correction in stable ID order. Dynamic boxes must not also be in the static world. Angular motion, general shapes and continuous dynamic contacts remain open. Dense overlaps can still be expensive.

The release benchmark `cargo test --release -p gana_runtime separated_dynamic_boxes_benchmark -- --ignored --nocapture` measured 2.21 ms before the sweep and 49.5 us after it on one local run with 1024 separated stationary boxes over 50 steps. This synthetic case has no contacts or gravity and does not represent a crowded scene.

Scene box colliders can carry optional body settings. Dynamic boxes must be unrotated leaf roots with positive scale and no terrain and cannot be triggers. Play sessions simulate them in a scene snapshot and update only that snapshot's positions. Character queries include the current dynamic boxes. Static geometry remains separate. Scene format 20 loads boxes as static, and older prefab hashes remain compatible when body settings are absent.

PlaySession queues trigger transitions in fixed-tick order. Drain them with drain_trigger_events. Moving boxes are checked against static trigger volumes after each tick. Initial static and dynamic overlaps generate enter events. The queue is bounded and an advance that would overflow fails without committing the simulation step. Character trigger events are still open.

Runtime terrain queries cache heightfields and world transforms for each play session. Axis-aligned boxes sample the center and four bottom corners against upward-facing terrain surfaces. This approximates contact on slopes and can miss narrow features or fast lateral crossings. General mesh and angular contacts remain open.

## Cached terrain queries

The cached_terrain_query_benchmark compares the old scene query with the cached query. One release run of 1000 identical queries with 1000 unrelated scene objects took 141.30 ms uncached and 55.3 us cached. Cache construction is excluded. This synthetic result does not measure varied terrain or full frame time.

## Distance constraints and physics inspection

BoxDynamics supports fixed distances between the centers of two dynamic boxes. Constraints are solved in stable ID order with the contact iterations. Removing a body removes its joints. These translational constraints have no angular motion or static anchors, and their corrections can conflict with static geometry. Scene authoring for joints remains open.

The editor can draw all box collider bounds in edit and play modes. Trigger bounds use a dimmer line. The overlay is a view setting and does not change the scene or undo history.

## Visual graph runtime

The runtime compiles graphs with typed numeric and boolean inputs, explicit execution links and bounded node counts. Start and tick events run in stable ID order. Numeric variables are local to a GraphState. Branches select an execution port and Emit returns a numeric signal to the caller. Cycles and missing connections are rejected. Failed execution leaves state unchanged. Version 1 graph files are validated on load and save. The editor provides a canvas for adding, moving and connecting nodes. A play session can run a compiled graph on fixed ticks, with signals returned to the caller. Scene files store one graph and its layout. Per-object graphs remain open.

Graph state tracks committed tick events. Every ticks and After ticks gate execution against this count. Failed execution does not advance the count. Tick count is exposed as a numeric node and loses integer precision at large counts.

## World partition index

The core provides a deterministic horizontal cell index using double-precision world coordinates. Closed bounds are indexed in every touched cell, and queries return exact intersecting IDs once in sorted order. Updates validate before replacing the old entry. Items spanning more than 4096 cells are rejected. This index does not yet load or render scene data.

## World streaming requests

WorldStreamer plans load and unload requests for nearby occupied cells. Separate load and unload distances reduce boundary churn. The resident and in-flight limits are bounded, requests carry unique tickets and stale completions are rejected. The caller owns IO, payload installation and cancellation. The planner does not yet load scene files or render streamed cells.

## Background cell worker

WorldLoader runs caller-provided cell loading on a worker thread. Capacity includes queued, running and completed results until polled. Cancellation discards results cooperatively. Drop does not wait for blocked IO; explicit shutdown waits for the worker. Payloads must be installed by the caller after checking the stream ticket.

## World cell scene storage

WorldCellStore saves one validated versioned scene per cell and loads it through WorldLoader. Filenames derive from signed cell coordinates. The caller must acknowledge the current stream ticket before installing a loaded scene. Cross-cell object references, automatic scene partitioning and renderer integration remain open.

## World index files

The versioned world index stores cell size and item bounds, then rebuilds cell membership on load. Parsing rejects duplicate IDs, nonfinite bounds and oversized indexes. WorldCellStore reads and atomically writes world.gana-index. Index and cell files are separate writes and are not a transaction.

## Scene partition construction

WorldPartition::from_scene indexes object bounds after composing parent transforms and including referenced LOD bounds. Built-in cubes use their unit bounds. Lights and other non-object scene data are excluded. Existing scene transforms remain single precision.

## Editor world index export

The Windows editor exports a world index from the current scene using Export world index in command search. Cell size defaults to 128 units and can be doubled or halved between 16 and 4096 units. Export writes only the index and does not split the scene into cell files.

## Scene cell ownership

WorldSceneCells splits root hierarchies by root position, preserving object IDs, colliders, assets and complete prefab links. Children remain with their root across cell boundaries. Coverage bounds record overhangs. Global lighting and the scene graph remain in a separate scene. Cross-owner prefab links are rejected.

## World cell catalog

WorldCellCatalog indexes actual content bounds for each owning cell and serializes the coverage. The streaming planner can request an owner cell when a child extends into the observer's range. Catalog searches use a spatial index and retain the existing ticket and residency limits.

## World bundle export

WorldBundle exports global scene data, owned cell scenes and a coverage catalog into a new directory. The catalog is written last. Existing directories are never overwritten. Failed exports leave an incomplete directory for inspection. Bundle opening validates the catalog and global scene; individual cell files are checked on load.

## Editor world bundles

The Windows editor can export a new world bundle through command search. The selected parent receives a new Gana World directory. Existing directories are never overwritten. Export currently runs on the editor thread.

## Streamed world runtime

StreamedWorld coordinates the catalog, worker and ticket planner. Its update installs current results and unloads departed cells. Duplicate object IDs and cell-level global data are rejected. Failed cells are excluded until retry_failed is called. Cell scenes are exposed to the caller; renderer and physics integration remain open.

## Resident world snapshots

Resident cells can be combined with the global scene into a validated snapshot. Shared resources are deduplicated and conflicting identities are rejected. The snapshot is useful for editor previews and is rebuilt when residency changes.

## World bundle preview

The editor can open an exported world bundle in a separate read-only viewport. Right drag and use the usual flight controls to move through cells. Escape restores the original camera and leaves the source scene intact.

## World streaming byte budget

An optional byte budget selects nearby cells using their serialized file sizes. Actual loaded byte counts are checked before installation. This limit excludes decoded heap allocations, global data and GPU resources. Move the observer to release cells and admit others.

## World origin frames

WorldOrigin tracks a double-precision origin and converts between world coordinates and local f32 positions. Rebasing returns the shift to subtract from local state. Rendering and physics still need to adopt this frame.

## Terrain chunk surfaces

Terrain chunks can attach the full heightfield surface using matching global UVs. Texture clones share immutable pixel storage, so chunks do not duplicate the underlying texture pixels. The surface must be rebuilt after terrain paint or layer changes.

## Terrain render cache

TerrainRenderCache retains CPU meshes across camera updates. Height edits rebuild affected chunks and surface changes refresh the shared surface and chunk UVs. A renderer can consume its meshes without regenerating unchanged geometry.

## Terrain in world previews

The read-only world preview replaces invertible terrain instances with cached, distance-based chunk meshes. Chunks inherit the terrain transform and share surface pixels. The original terrain remains available to the source scene.

## Texture mipmaps

The preview uploads complete mip chains and uses trilinear filtering. Color averages in linear light, data averages directly and normal maps are renormalized. GPU textures are shared by content and usage.

## Incremental texture uploads

The Windows preview starts large textures with coarse mip levels and uploads finer levels over subsequent frames within an 8 MiB transfer budget. Visible pending textures request another frame. CPU mip generation remains synchronous.

## Background texture processing

Large texture mip chains are generated on a bounded background worker. The viewport polls completed results and retains its upload budget. Small textures are processed immediately.

## GPU texture residency

The preview tracks uploaded mip pixel bytes against a 256 MiB limit. It evicts least recently used textures outside the current frame before allocating more. When the visible working set cannot fit, refinement stops until the view changes. Driver overhead is excluded.

The complete-chain OpenGL device tracks usage in an ordered index. Pressure
walks oldest entries until enough bytes can be reclaimed, skipping textures
used by any pass in the current frame and keys protected by the current
surface. An impossible eviction plan leaves the cache intact. Repeated use
within one frame does not update the index again. Player profiles report
resident payload, budget, texture count, cumulative evictions and pressure
failures. Payload estimates exclude driver overhead.

## Navigation mesh queries

The runtime validates convex polygon topology and finds paths through shared portals with A*. Queries project endpoints onto walkable surfaces and can exclude blocked polygons.

## Navigation corridor smoothing

A funnel removes unnecessary portal midpoints from paths in the XZ plane. Height-aware movement should sample the surface along each segment.

## Navigation spatial queries

Navigation meshes use a horizontal spatial index for endpoint queries, with a linear fallback when indexing limits are exceeded.

## Dynamic navigation exclusions

World-space boxes exclude intersecting polygons using horizontal separating axes and vertical bounds. Overlapping obstacles retain their exclusions until all are removed.

## Heightfield navigation builds

The heightfield builder checks triangle slopes and conservatively erodes walkable cells for agent clearance. It preserves the terrain triangle diagonal and accepts blocked grid cells.

## Navigation preview

Select a terrain and run Build terrain navigation preview from command search. The read-only overlay follows the terrain transform and is hidden when the source mesh changes. Clear navigation preview removes it.

## Navigation agents

Agents follow smoothed paths at a horizontal speed and sample surface height between waypoints. Obstacle revisions trigger replanning, including recovery when a blocked route opens.

## Navigation agent movement

Agents follow surface heights along a corridor and replan when their obstacle set changes. Multiple-agent avoidance remains separate.

## Navigation mesh files

The versioned Gana navigation format preserves vertex bits and polygon indices. Editor previews can save and load terrain-local navigation files.

## Crowd steering

Crowd movement samples candidate velocities against nearby agents and constrains motion to each navigation corridor. It uses up to 32 neighbors and short substeps. Dense crowds can still require additional handling.

## Skeletons and skinning

Skeletons validate parent links, bind transforms and normalized vertex influences. The runtime provides CPU reference skinning with inverse transpose normal transforms. Import and rendering integration remain separate work.

## Animation sampling

Animation clips validate channel uniqueness, key ordering and finite values. Local pose sampling supports step, linear and time-scaled cubic interpolation. The runtime supports looping, reverse and one-shot playback and masked pose blending.

## Pose blending

Local poses can be blended with per-joint masks. Invalid weights and incompatible pose lengths are rejected.

## Animation state machines

The runtime state machine evaluates ordered transitions using flags, numbers and one-tick triggers. Crossfades advance both clips and complete before another transition is accepted.

## glTF rig import

The rig importer reads skin joints, ancestor transforms, inverse bind matrices and translation, rotation and scale animation channels. It supports step, linear and cubic tracks. Compressed buffer views are rejected. The static mesh import path remains separate.

## Animation events

Clips carry ordered event markers. Playback can deliver markers crossed in either direction, including loops, with bounded event output.

## Root motion

Root motion extraction computes rigid translation and rotation deltas across unwrapped clip times, including reverse playback and complete loops.

## Two bone inverse kinematics

The runtime solves direct three-joint chains in skeleton space using a pole point. It clamps unreachable targets and rejects nonunit chain scales and degenerate bones.

## Skinned mesh import

The character importer combines a glTF mesh node with its rig and maps up to four vertex influences to skeleton indices. Mesh positions remain in bind space. Morph targets and additional influence sets are rejected.

## Animation retargeting

The retargeter maps local rotation changes between rest joint frames and preserves target bone translations. It requires unit rest scales and explicit joint pairs.

## Morph targets

Character import supports sparse position and normal blend shape deltas and animated weight tracks. The runtime applies blend shapes before skinning. Morph tangent deltas are rejected.

## Character preview

Use Ctrl+P and choose Preview animated character to open the first skinned node in a glTF or GLB file. The isolated preview supports play, pause, clip selection and closing without changing the scene. The example is examples/assets/animated-character.gltf. Preview deformation currently runs on the CPU and refreshes the OpenGL buffer.

## Spatial audio mixer

The runtime mixer supports bounded voices, stereo output, spatial panning, distance attenuation, doppler and linear resampling. Listener and source inputs are validated.

## Audio buses

Effects, music and voice buses have independent gains. The mixer applies a master gain, bounded feedback delay and output clipping.

## Audio zones

Spherical zones blend reverb settings by listener distance. The strongest overlapping zone wins.

## Wave audio import

The WAV importer supports mono and stereo PCM at 8, 16, 24 and 32 bits and 32-bit float. It validates RIFF chunks and sample layout.

## Particle simulation

Particle emitters use a fixed timestep, seeded randomness and a bounded pool. They expose position, size and color instances for rendering, with gravity, drag, cone emission and lifetime interpolation.

## Projected decals

The decal projector clips source triangles to an oriented box and emits world-space geometry, normals and UVs. A facing threshold and triangle limit bound the result.

## Weather timeline

Weather timelines blend wind, cloud, rain, snow, wetness and visibility across a repeating 24-hour clock.

## Sky model

A low-cost analytic sky approximation uses solar direction and cloud coverage. Solar direction is calculated from latitude, day and solar hour.

## Height fog

Height fog integrates an exponential density field along a segment to calculate transmittance.

## Surface motion

Water waves provide height and analytic normals. Vegetation wind bends vertices by height while keeping roots fixed. These helpers are available for renderer integration.

## Behavior trees

Memoryful sequences, selectors, decorators, waits and actions run under a per-tick operation budget. Running actions receive abort callbacks on reset.

## Waypoint routes

Routes support one-shot, looping and ping pong traversal with per-waypoint dwell times.

## AI perception

Sight queries filter by distance, angle and a caller-provided occlusion test. Bounded memory retains last-seen positions. Hearing queries sort audible noise by distance.

## Behavior inspection

Behavior trees expose the last status of each node for diagnostic views.

## Datagram transport

The runtime provides nonblocking UDP sockets and a bounded peer protocol with ordered reliable delivery, retransmission and best-effort messages. Session IDs distinguish sessions and do not authenticate peers. Payloads are limited to 1150 bytes.

## Session membership

The session host tracks authenticated identities supplied by the application, connection generations, timeouts and reconnect reservations.

## Connection recovery

Reconnection preserves the player ID within the grace period and rejects stale connection generations.

## Snapshot replication

The authoritative world produces component deltas against acknowledged baselines. Clients apply deltas atomically and retain a bounded snapshot history.

## Message fragmentation

Large messages can be split into transport-sized fragments and reassembled out of order under bounded memory and expiry limits.

## Client prediction

A bounded prediction buffer records ordered inputs and runs a caller-supplied deterministic simulation step.

## Client reconciliation

Reconciliation replaces the predicted state with the authoritative state and replays outstanding inputs. Failed replay leaves the buffer unchanged.

## Remote interpolation

Remote pose buffers accept reordered samples, interpolate translation and rotation, and bound extrapolation.

## Network diagnostics

Peer statistics expose traffic, duplicate packets, retransmissions, pending messages and smoothed round trip time.

## Network integration tests

An integration test sends fragmented snapshots through the reliable channel with simulated loss and reordering, then acknowledges the applied snapshot.

## Retained UI

The runtime UI tree supports anchored, row and column layouts, clipping, pointer capture and keyboard focus. It emits draw commands for a renderer.

## UI input

Buttons expose focus and click events. Disabled and hidden subtrees are excluded from interaction.

## UI documents

`UiDocument` validates and round-trips retained UI trees in the versioned `gana-ui 1` format. It preserves node order, layout, visibility, colors and UTF-8 text. Input is limited to 4 MB, 16,384 nodes and 4,096 bytes per text value. Invalid hierarchies and nonfinite values are rejected. Editor authoring and player rendering still need integration.

## Camera sequences

Camera sequences sample position, quaternion rotation and vertical field of view from validated keyframes.

## Cinematic cameras

Camera sequences support linear, smooth and time-aware cubic position interpolation with quaternion slerp. PlaySession can own an optional cinematic timeline. Its clock advances by simulated time, including paused single steps. The cinematic overrides the camera pose until explicitly stopped and holds the final pose at the end. The full pose retains field of view and roll for renderers that support them.

## Save slots

Local save slots use a versioned header, bounded reads, CRC checks and atomic
replacement. Writers lock per slot and retain the previous valid primary.
Recovery and sequential migrations are explicit and leave stored data unchanged
until requested. World transform overlays bind to a stable world ID and validate
catalog references. Play checkpoints combine those overlays with player, graph
and scene behavior state. Restoration validates a candidate before committing
it to the live session. Dynamic box state and cinematic playback are included
in version 2 play checkpoints. External systems and the world-origin frame
remain caller-owned. See [local save games](save-games.md) for limits and failure behavior.

## Localization

The catalog supports language fallback, explicit integer plural rules and named message placeholders.

## Native plugin SDK

The plugin SDK provides a versioned C ABI, a trusted library loader and an example plugin. [Plugin guide](plugins.md) describes the lifetime and callback contracts.

## Project templates

The project generator creates standalone Rust projects using local Gana dependencies. It refuses to overwrite existing destinations.

## Game packaging

The packaging tool creates reproducible ZIP archives from a built executable and explicit assets. It verifies file hashes and refuses to overwrite existing output.

## Local crash reports

The runtime can write a bounded local crash report with build, platform and optional backtrace details. Reports are never uploaded automatically.

## Timeline playback

A cinematic timeline combines a camera sequence with named markers. The player supports seeking, looping and bounded marker delivery.

## Release workflow

The Windows editor package workflow builds, tests, packages and verifies the editor. It uploads the resulting archive as a workflow artifact.

## Hierarchical depth

The core can build a conservative max-depth pyramid from a forward-depth buffer. Bounds are only rejected when every covered sample is nearer, including clear pixels and odd-sized edges. Queries require the same view and frame; the editor currently uses its bounds hierarchy and frustum culling, without a GPU depth pass.

## Dynamic resolution

The runtime provides a frame-time controller with a smoothed timing history, hysteresis, bounded scale steps and a settling period. It returns render dimensions for the caller to apply. The current editor viewport does not yet render into a dynamically sized target.

## CPU jobs

The runtime offers a bounded worker pool for independent tasks. Jobs return typed results, support cooperative cancellation and isolate panics so workers can continue. A full queue returns an error to the caller. Polling leaves unfinished jobs available for later checks. Dropping the pool closes submissions, drains already queued jobs and joins workers, so shutdown can wait for running work to finish.

## Structured diagnostics

`DiagnosticLog` is a cloneable, thread-safe in-process log with a bounded entry count, monotonic sequence IDs, severity and sequence filters, and validated limits on message and field sizes. Retention drops the oldest entry when full. It does not write logs to disk or provide global tracing.

## Shader program cache

The Windows viewport can reuse OpenGL program binaries when the driver supports them. The cache key includes driver identity, shader source and binding layout. Invalid or rejected entries fall back to compilation. Set GANA_SHADER_CACHE to override the cache directory.

## Memory accounting

Resource owners can reserve tracked bytes by category and release them automatically. Snapshots expose current usage, peaks and active reservations. A shared limit rejects growth without changing the existing reservation. These are explicit subsystem estimates, not a process-wide allocator measurement.

## Quality tiers

Low, medium and high runtime presets provide starting shadow, texture, world streaming and resolution budgets. Each setting can be overridden by a project. The editor does not yet expose a global preset selector.

## Benchmark comparisons

Use `python tools/compare_benchmarks.py baseline.json candidate.json` to compare measured metrics. Each metric specifies value, unit and direction (lower or higher). The command rejects mismatched metrics and exits with status 1 for regressions beyond the configured tolerance. Compare runs from the same hardware and build configuration.

## Virtual texture residency

The runtime tracks tiled texture requests, coarse mip fallback and physical slots with pinned roots and least recently used eviction. The caller owns GPU page uploads and page table updates. The OpenGL atlas samples physical pages through a page table. Hardware sparse texture allocation remains unimplemented.

## Diffuse light probes

The core projects weighted linear radiance samples into second-order spherical harmonics and interpolates probes in a regular grid. Irradiance evaluation applies cosine convolution. Probe baking, scene persistence and viewport shading integration remain open.

## Asset search

The asset panel filters scene asset names or project paths by case-insensitive search terms. Click the search field, type and press Enter. Clear the field to show all assets. Selecting a filtered row still places the corresponding asset.

## Static mesh collision

MeshCollision builds shared local-space bounds trees for explicitly selected static mesh objects. Ray queries handle transformed instances and return the nearest two-sided triangle hit. Swept mesh collision and automatic scene integration remain open.

## Playable game folder export

The editor can export a scene and a copy of the Windows executable into a new game folder. The player loads its scene without editor panels. Existing folders are preserved. Use a release build for distribution. The command line packager also accepts a scene.

The package places `gana_player.exe` in `bin` and `main.gana-scene` in `assets`. Optional HLOD and behavior bundles use the same scene stem. A copied player discovers this layout beside its executable; `--play-scene` can select another scene explicitly. Run `cargo run -p gana_editor -- --player-package-smoke-test` from the repository root to export a temporary package, launch its copied player, and require a successful viewport smoke result. The test times out after 45 seconds and removes its temporary folder. It requires a Windows desktop and available OpenGL context; it verifies startup on the development machine, not clean-machine dependencies or editor/runtime visual parity.

## Player start

Set player start from view stores the current camera direction and feet position in the scene. Play and exported games use this start. Clear player start restores the automatic spawn. Changes support undo and redo.

## Standalone mouse look

The Windows player captures relative mouse movement after a click. Escape releases the mouse, and a second press closes the player. Focus loss and pause release capture. Right-drag remains available if raw input registration fails.

## Graph visibility

A Set visibility node takes an object ID and a boolean. During play it changes the object's rendering and shadow casting. Colliders remain active and can block rays. Hidden objects do not receive targeted interaction events. Missing object IDs are rejected when the graph starts.

## Player interaction

The On interact node runs once when the player presses E. A press between simulation ticks is queued. Connect it to actions such as Set visibility. The event is global to the scene.

## Authored mesh ray colliders

Toggle mesh ray collider registers an imported static mesh for ray queries. The setting saves with the scene and loads into play. Mesh ray colliders do not provide character or rigid body collision. Use box colliders for those cases.

## Object interaction

On interact with object runs when the player presses E while looking at a visible object's box or mesh ray collider within three metres. Terrain and closer colliders can block the ray. Set the object ID in the graph node.

## Player HUD

The standalone player shows a crosshair and an interaction prompt for targeted graph events. Both overlays can be toggled in the editor and are saved with the scene.

## Windows audio preview

Preview WAV audio opens a file and plays it through the engine mixer and Windows audio output. Stop audio preview ends playback. A silent device smoke test checks opening, buffering and closing the output.

## Scene audio

Scenes store bounded PCM clips and one audio emitter per object. Emitters can start when play begins or when the player interacts with a visible object. The runtime mixes clips through effects, music and voice buses, with optional spatial attenuation and looping. The Windows play session supplies the audio output device and pauses playback with the session.

Scene format 26 embeds clips and emitter settings. Older scenes load with no emitters. World cells retain the clips referenced by their emitters and deduplicate shared clips when combined.

## Scene UI documents

Scene format 27 can embed one versioned UI document. World bundles retain it in global scene data. Play sessions validate the document before starting and expose its layout and input tree. Older scenes load without a UI document.

Windows play renders the retained UI over the scene with viewport clipping, alpha blending, labels and button focus indicators. Image nodes reference texture content IDs in scene mesh assets. Missing images show a placeholder. Windows UI labels and buttons rasterize UTF-16 text through the installed Segoe UI font system. Text textures use a bounded cache. Editor chrome still uses the bitmap font.

Play sessions queue UI focus and click events in arrival order, with a bounded queue. Pointer capture is cancelled on pause. Windows forwards pointer input and Tab/Enter focus actions to the session. Tab releases relative mouse capture when a UI control receives focus.

The On UI click graph event targets a button ID. Play validates each reference against the scene UI and processes clicks in arrival order on the next simulation tick. Clicks survive frames with no simulation step. Graph state and signals commit with the simulation step.

Visual graphs can set visibility on a UI node using a boolean input. Hiding a panel hides its descendants and prevents their input. Visibility changes apply after a successful simulation step.

## Decoded world memory budget

An invalid observer query preserves the previous budget exclusion details.

`failed_cells` retains load and validation errors for inspection. After repairing
a cell, `retry_failed_cell` clears its error and cached sizes for the next update.
`retry_failed` clears all failed cells and size caches.

`set_budgets` changes limits for the next update. Existing cells can temporarily
exceed a newly reduced limit until streaming processes the change. Zero limits
are rejected without changing the current budgets.

`budget_exclusion_details` reports remaining serialized and estimated budgets
and known required bytes for each excluded cell. An unknown estimate is `None`
until the cell has been decoded. Values reflect candidate selection order.
`cell_diagnostics` provides a read-only catalog-cell snapshot with streaming
state, pending ticket, known sizes, exclusion details and any failure message.
Unknown cells return `None`. Sizes can reflect the last successful load.
Candidates beyond the resident cell limit are not reported as budget exclusions.
Updates also report decoded loads rejected before installation. Stream metrics
count these events separately from IO failures and planned exclusions.

StreamedWorld can limit estimated resident cell heap allocations. The estimate counts shared mesh, texture, terrain and audio allocations once per scene. The loader learns each cell estimate after its first decode and checks the budget before installation. Global data, GPU memory, allocator overhead and transient IO or decode buffers are outside this limit. The Windows world preview uses the medium decoded budget and shows estimated usage and excluded cells.

## World streaming measurements

World updates report successful submission-to-install latencies. Diagnostics expose resident, pending, excluded and failed cell counts alongside serialized and estimated resident bytes. Pending loads include completed results awaiting installation.

Run `cargo run --release -p gana_runtime --example world_traversal -- --side 12 --objects 4 --budget-kib 1024` for a synthetic disk-backed serpentine traversal. The workload creates a temporary bundle, walks each cell and emits JSON compatible with `tools/compare_benchmarks.py`. The workload fields must match for meaningful comparisons. Update timing includes planning and polling, with up to 65,536 recent samples. The benchmark sleeps 100 microseconds between polls and reports load latency through installation. Bundle generation is outside the timed interval. Results depend on filesystem caching, hardware and scheduler behavior. The scene uses built-in cubes and does not measure rendering or GPU memory.

## Distance-based simulation

SimulationLod schedules explicitly registered tasks once per fixed tick using horizontal distance, hysteresis and a bounded update count. The oldest due tasks run first, with entity IDs breaking ties. Full, reduced and distant tiers use configurable tick intervals. Sleeping tasks retain state and receive one tick of elapsed time when awakened.

BehaviorLod connects this scheduler to behavior trees through entity-scoped callbacks. Call it once per fixed tick with the same step duration used at construction. Scheduled actions receive elapsed simulation time, including delays from the update budget. Removing a tree aborts running actions. Sleeping leaves actions suspended until wake or removal.

Use this only for systems that tolerate delayed updates. Physics, authoritative networking and input remain on their existing fixed-step paths. The scheduler is an opt-in runtime API and is not yet connected to scene authoring or automatic world streaming.

## Runtime mesh LOD selection

MeshLodSelector selects a mesh using the camera distance to the transformed center of the base mesh bounds. It tracks the selected level by object ID, applies the scene chain's hysteresis and discards old history. Begin a frame before selecting visible objects and clear the selector when replacing a world. The Windows viewport and player rendering path use the same selector. A standalone renderer can use it without depending on editor code.

## Streamed terrain preview

The world preview renders nearby heightfields as cached terrain tiles. Streaming changes preserve tile caches for unchanged terrain instances and update their transforms and material overrides. Replacing a heightfield rebuilds its cache. Terrain edits and surface changes can invalidate individual tiles through TerrainRenderCache.

The Windows viewport and player also render terrain tiles with distance-based detail. The selected terrain stays on its source mesh during editing. Tile meshes and textures participate in GPU resource retention. Shadow maps render the same tiles and invalidate their cached depth when the selected tile geometry changes. Terrain outside the viewport falls back to the source mesh for shadow casting.

## Hierarchical LOD

HlodTree validates nested groups of scene objects and world-space proxy meshes. A distant parent proxy replaces its entire subtree for rendering. Nearer groups can select their own proxies independently. Selection uses a 10% hysteresis band and leaves scene and simulation state unchanged.

The versioned gana-hlod document stores group IDs, parent IDs, proxy mesh IDs, transforms, distance thresholds and member object IDs. Encoding and decoding validate references against the scene. Dynamic bodies cannot be grouped. A proxy is suppressed when any member is hidden by gameplay. The Windows viewport and player render selected proxies in both color and shadow passes.

The editor can create a group from a root mesh and its descendants, adjust its distance, refresh its world transform and save a separate document. The root mesh becomes the proxy. Exported games include the document beside the scene and validate it at startup. Preview falls back to original objects when a document becomes invalid, and the validation command reports the error.

The editor can bake a group's static objects and all descendant groups into a combined proxy mesh in the selected group's local space. Baking uses original scene geometry, so results are independent of child proxy bake order. It preserves material factors, texture bindings, normals and mirrored winding. Mesh limits apply. The editor can stage up to 64 proxy bakes in a worker and applies them in one undo step only if all succeed and the scene and groups still match the original snapshot. Cancellation is checked between groups. HlodBakePlan validates the hierarchy once for the batch. An optional simplified bake tries progressively coarser static mesh grids and rejects unsafe or ineffective reductions.

## Runtime rendering and simulation helpers

RenderBatcher groups visible imported meshes by selected LOD, material override and winding, and splits them at the caller's instance limit. It produces submission data for a renderer. Built-in cubes and terrain use separate paths. LightClusters builds conservative point and spot light lists for a bounded world-space grid. The Windows preview still uses its existing light selection and draw paths. A production renderer must consume the new data to use these helpers.

SceneSimulationLod refreshes registered objects' world positions before each fixed tick. It remains opt-in for work that tolerates delayed updates. RouteNavigator combines a navigation agent with waypoint waits and route modes. AnimationPoseLod reduces pose sampling frequency by distance while advancing playback and events every update. Reset its cache when changing the clip or skeleton.

## Scene audio zones

Scene format 28 stores spherical reverb zones attached to objects. SceneAudio updates zone centers from world transforms. Radii are measured in world units. The mixer selects the strongest overlapping zone. World cells keep each zone with its owning object. Older scenes load without zones.

## Project registry indexing benchmark

Run `cargo run --release -p gana_assets --example registry_index -- 1000` to compare a whole-registry snapshot per model with the rollback-based indexer. The synthetic workload writes small glTF files sharing a four-byte dependency. File creation is outside the timed interval. Four alternating runs report the median and verify identical registry contents. Filesystem caching and hardware affect results. One local Windows run measured 625.89 ms for snapshots and 544.08 ms for the rollback path. This workload does not represent large texture imports.

## Asset watch benchmark

Run `cargo run --release -p gana_assets --example asset_watch -- 1000` for a synthetic metadata polling workload. The baseline canonicalizes and stats each file three times. Watch startup includes the initial scan. Detection uses a 50 ms polling interval and two stable observations. A local Windows run measured 141.80 ms median for the baseline scan, 139.90 ms startup and 402.36 ms detection. File creation is excluded. The editor uses a 3 second interval, and real costs depend on the filesystem and number of registered files.

## HLOD bake plan benchmark

Run `cargo run --release -p gana_runtime --example hlod_bake_plan` to compare repeated hierarchy validation with a shared plan. A local Windows synthetic scene with 64 groups and 640 cubes measured 6.58 and 6.41 ms for repeated validation versus 3.65 and 3.50 ms for the shared plan. Each number is the median of five alternating runs. Both paths bake the same triangle count. Scene construction is excluded. Results depend on scene structure and hardware.


## Viewport diagnostics

The optional editor overlay records CPU time from the start of viewport drawing through world and post-processing submission. It excludes editor UI drawing and does not synchronize the GPU. A bounded 120-frame history reports median and p95, refreshed every 15 frames. Target memory estimates include RGBA16F color and an estimated four bytes per depth pixel, plus two half-resolution bloom textures when enabled. Driver overhead, other resources and total GPU memory are excluded. Direct fallback is indicated when the requested framebuffer cannot be created.

On OpenGL 3.3 or newer, an optional ring of timestamp queries measures GPU elapsed time for world rendering and post-processing separately. The world interval includes viewport setup and shadow rendering. The post interval covers the final composite and any enabled post passes. Both exclude editor UI drawing. Results arrive on later frames and are displayed without waiting for the GPU. If all six slots are busy, the renderer skips issuing a sample. Unsupported contexts report timing unavailable. Queries are released when diagnostics are disabled or the renderer shuts down. These intervals can include GPU idle time and are not a total frame measurement.

Run the Windows release editor with `--gpu-timing-bench` to compare diagnostics on and off. A small synthetic PBR scene is warmed before each block, with 20 synchronized frames per setting across two orders. The measurement includes the overlay and driver synchronization. A local NVIDIA OpenGL 4.6.0 run at 1184x741 measured 0.380 ms with diagnostics off and 0.469 ms on. This single run does not establish overhead in production scenes.

## Viewport contact shading

The optional Windows editor preview samples a 24-bit depth texture in the final post-processing pass. It reconstructs view-space positions using the viewport projection and estimates local occlusion from 16 samples within a 0.65-unit radius, limited to 24 pixels. Neighbor depths provide an approximate surface normal. The result darkens scene color before bloom is added. It can also darken direct lighting and emission, so it remains an artistic screen-space approximation. Off-screen geometry is unavailable and depth edges can produce artifacts.

The setting is session-only and off by default. It requests an HDR target even when bloom and FXAA are off. The renderer falls back to the direct preview if target creation fails. Play and exported player views do not use this effect. The depth reconstruction must be updated if the viewport projection changes.

Run `--contact-shading-smoke-test` on Windows to check the effect, restoration and FXAA compatibility. Run `--contact-shading-bench` in a release build for synchronized frame measurements. A local NVIDIA OpenGL 4.6 run on a synthetic corner scene measured 0.533 ms off and 0.708 ms on without FXAA, and 0.616 ms off and 0.620 ms on with FXAA low. Each median used 24 frames. The small scene and variable tails limit conclusions.

## Mixed scene viewport profiling

Run the Windows release editor with `--viewport-profile` from the repository root. The synthetic scene contains 576 objects, including 144 imported spheres and 432 built-in cubes, four local lights and four material variations. The profiler measures an overview, a close view and an overview with shadows disabled. Each view is warmed for three synchronized frames per block, then measured for 12 frames in each of two opposite-order blocks.

CPU submission includes editor drawing with diagnostics enabled. Synchronized frame time also includes the `glFinish` wait. GPU world and post timings come from delayed timestamp queries on warmed frames and exclude editor UI. The output includes one `GANA_PROFILE` JSON record per view with the window dimensions and encoded OpenGL vendor, renderer and version. GPU fields are null when unavailable.

A Windows release capture on 2026-12-24 at 1184x741 on an NVIDIA GeForce RTX 4070 measured CPU submission p50 of 0.180/0.395/0.155 ms and synchronized frame p50 of 0.774/0.988/0.681 ms for overview/detail/overview without shadows. Corresponding GPU world/post p50 values were 0.087/0.054, 0.104/0.053 and 0.067/0.054 ms. In two consecutive captures, GPU medians stayed within about 2%, while CPU submission medians varied 13-27% and synchronized frame medians 10-21%. This synthetic, single-machine sample is a workflow baseline, not a hardware target or production performance claim.

Capture two runs with PowerShell and compare them from the repository root.

```powershell
.\target\release\gana_editor.exe --viewport-profile | Out-File -Encoding utf8 baseline.txt
.\target\release\gana_editor.exe --viewport-profile | Out-File -Encoding utf8 candidate.txt
python tools/compare_viewport_profiles.py baseline.txt candidate.txt
```

The comparison rejects mismatched scene versions, views, window dimensions and device identities. Optional `--max-regression-percent 10` fails when any synchronized frame median increases by more than 10%. Repeat measurements before drawing conclusions. Driver scheduling and small sample sizes can affect tails.

Two local Windows release runs on NVIDIA OpenGL 4.6.0 at 1184x741 measured overview frame medians of 2.393 and 2.437 ms, detail medians of 1.428 and 1.449 ms, and shadow-disabled overview medians of 2.456 and 2.541 ms. Overview GPU world medians were 1.326 and 1.345 ms. These synthetic results do not establish production scene performance.

## Viewport quality benchmark

Run the Windows release editor with `--post-bench` to measure the synthetic PBR smoke scene. The benchmark warms each configuration after resizing, synchronizes with `glFinish` and measures 14 full preview frames in two opposite-order blocks. It includes editor drawing and driver synchronization. Configurations are direct rendering, Performance at 75% scale with FXAA low and bloom off, full-scale FXAA low with bloom off, and full-scale FXAA high with bloom off.

Two local runs on NVIDIA OpenGL 4.6.0 621.14 with an 1184x741 editor window measured medians of 0.315/0.352 ms direct, 0.353/0.358 ms Performance, 0.380/0.354 ms FXAA low and 0.353/0.394 ms FXAA high. This small scene is too light and the results too variable to establish a performance advantage. Measure representative worlds on target hardware before selecting a default.

The editor contact-shading preview accepts session-only radius and strength uniforms. Its depth-based approximation affects the composited scene color, including emission. It remains excluded from play and player rendering.

## Particle emitter lifecycle

The runtime particle pool uses fixed simulation steps and a seeded random sequence. Stop prevents new emission while existing particles drain. Resume retains the sequence and fractional emission. Restart clears the pool and timing state and replays the original seed. These controls are runtime APIs; scene authoring and rendering integration remain open.

Particle instance extraction can sort by camera view depth for alpha blending while preserving simulation order. Equal depths retain their original order. Sorting uses additional temporary memory. The runtime example particle_order_bench measures extraction and sorting on a synthetic 20,000-particle workload.

Scene format 34 adds validated object-attached particle settings, seed and autostart state. Format 35 records particle baselines for linked prefabs. Older links default to an absent particle baseline, preserving existing local emitters as overrides. Settings live in the core so authoring and runtime share the same constraints. World cells retain emitters with their owning objects. Older scenes load without emitters. The scene limit is 256 emitters and one million total particle slots.

SceneParticles creates a runtime snapshot of scene emitters. Advance samples object world positions and derives bounded velocity for inherited motion. It supports start, stop, restart and bursts by object ID. Changes to settings require a new snapshot. Instance extraction is available to renderers.

Windows play and the exported player extract scene particle instances and render camera-facing alpha quads in back-to-front order. The FX inspector exposes validated setup, motion and color fields through the shared particle settings. This is a CPU simulation and immediate-mode preview path. GPU simulation, textured particles and production batching remain open.

## Streamed gameplay integration test

The streamed_gameplay integration test loads a disk-backed cell, runs a play session with a collider-triggered visual graph and dynamic box, advances a navigation agent and animation machine, then unloads and reloads the cell. The test harness coordinates navigation and animation explicitly. It does not establish automatic AI-to-physics or animation-to-scene synchronization. Run `cargo test -p gana_runtime --test streamed_gameplay`.

## Provisional reference performance budget

The Windows Ryzen 9 7900X profile in `benchmarks/windows-ryzen7900x-world.json` covers only the synthetic 144-cell traversal with four objects per cell and a 1 MiB decoded-cell budget. Three local release runs measured 151.5-152.9 ms elapsed, 16.9-21.5 us p95 update, 553-588 us p95 load and 1280 bytes peak estimated cell memory. The limits include headroom for scheduling and filesystem variation. These measurements exclude rendering, bundle creation and total process memory.

Run `cargo run --release -p gana_runtime --example world_traversal -- --side 12 --objects 4 --budget-kib 1024` at least three times on the reference machine, saving each JSON stdout to a separate file. Run `python tools/check_budgets.py benchmarks/windows-ryzen7900x-world.json run1.json run2.json run3.json --machine windows-ryzen7900x-local` to check metric medians. The machine label is supplied by the operator and is not verified automatically. Use a separate profile for different hardware or workloads. This is not a Gana 1.0 hardware specification or a GPU performance budget.

## Play snapshot rendering

The shared Windows world draw path reads the active play-session scene for geometry, visibility, materials, shadows and resource retention. Editing uses the authoring scene. Selection outlines and transform handles are restricted to editing. The `--render-snapshot-smoke-test` compares world pixels with and without an editor selection during play. This tests selection isolation, not complete editor and exported-game pixel equivalence.

Scene particle extraction can return contiguous per-emitter instance ranges with conservative world bounds. Windows play tests these bounds against the camera frustum before sorting and drawing visible quads. Simulation continues offscreen. Bounds are calculated from live particles, including their billboard size.

The Windows particle view reuses its instance buffer, sorts visible particles across emitters and reports visible instances and culled batches. The camera view does not alter simulation.

Windows play advances particles by the fixed clock's simulated time. Dropped catch-up time and the fractional render remainder do not advance particles. Single stepping advances one simulation tick. During catch-up, emitter transforms are sampled from the resulting scene.

The editor can run a temporary selected-emitter preview using SceneParticles. The preview forces emission in its snapshot, leaves authored autostart unchanged and stops on scene checkpoints, undo, redo or entry into Play.

Preview restart and burst commands target the currently selected emitter, starting or switching the temporary preview as needed. A burst requests 32 particles and respects capacity. These operations leave scene data unchanged.

## Particle preview snapshot benchmark

The single-emitter snapshot validates scene settings and resolves world transforms without copying scene assets. It can override autostart for the snapshot. Run `cargo run --release -p gana_runtime --example particle_snapshot_bench` and repeat with `-- --reverse` to compare against copying the scene first.

Two local Windows release runs with 10,000 synthetic objects and one emitter measured 1.272-1.365 ms for the single-emitter snapshot and 1.929-2.064 ms for the copy path, averaged over 30 iterations. The scene contains no mesh assets. Results depend on scene structure and hardware.

The Windows particle inspector invokes the same temporary preview operations as command search. Its smoke test clicks the controls and verifies their state changes.

Temporary particle previews support pausing and single stepping at 1/60 second. Pause and step target the selected emitter and do not change scene data.

Preview toggling switches between selected emitters. Paused previews do not request continuous redraws.

## Particle sprites

Scene format 36 adds an optional soft sprite to particle emitter settings. Older records use square quads. Linked prefab baselines track the sprite choice while preserving existing square hashes. The Windows renderer uses a shared procedural radial alpha texture for soft particles. The Color tab in the particle inspector exposes the choice. Arbitrary sprite textures and GPU simulation remain open.

Moving particle emitters sample a linear world-space path at each 120 Hz particle tick. Teleports and long gaps use the destination without inherited velocity. Catch-up remains bounded. The path approximates motion between scene samples.

The particle Motion tab exposes inherited emitter velocity from 0 to 2. A value of 1 preserves the previous behavior. Scene format 37 stores nondefault values and older scenes load with 1. New particles and bursts use the scaled velocity.

The particle Setup tab exposes an emission radius from 0 to 10000 world units. Zero preserves point emission and its random sequence. Positive radii sample uniformly within a sphere using the seeded generator. Scene format 38 stores nonzero radii and older scenes default to zero.

## Baked decals

The core can bake a projector onto a source mesh in source-local coordinates. The result preserves projected UVs, a material and an optional texture. A small normal offset reduces depth fighting. Bakes reject empty projections and invalid limits. The untextured option uses a white texture so UVs survive scene serialization. Live projection and automatic rebaking remain open.

Bake decal at view center casts the camera center ray onto the selected imported mesh. The projector is aligned to the view and uses a one-unit square footprint. The bake is stored in the source object's local space and follows its transform. Misses and singular transforms leave the scene unchanged. Projection and surface offset are evaluated in world space.

Use Edit view decal width, height and depth in Ctrl+P to set full world-space dimensions from 0.01 to 1000. Reset view decal size restores 1 by 1 by 0.5. Toggle view decal projector shows the current selected mesh's projection box. These settings stay in the editor session.

Use selected mesh base texture for decals copies the first bound base-color texture from the selected mesh for subsequent bakes. Clear decal texture restores the dark default. The baked mesh retains its texture after the session setting changes.

## Transparent mesh preview

Material alpha below 1 opts a mesh object into a back-to-front, depth-read-only Windows pass. Base-color texture alpha multiplies the material alpha. Textured decal bakes opt in with alpha 0.999. Transparent objects do not cast directional shadows. Sorting uses object bounds centers, so intersecting surfaces and mixed opaque and transparent slots can still show artifacts.

Edit decal red, green, blue and opacity in Ctrl+P to set the next bake's material factors from 0 to 1. Reset decal tint restores the default for the current texture selection. Existing baked meshes retain their values.

Edit decal surface offset and Edit decal minimum facing in Ctrl+P control the next bake's normal displacement and view projection facing threshold. Offset ranges from 0 to 0.1 world units and facing from -1 to 1. Reset decal surface settings restores 0.002 and 0.25. Top bakes use the offset and retain their fixed 0.5 facing threshold.

Freeze view decal projector in Ctrl+P holds its pose while the camera moves. Move decal projector left, right, up, down, forward or backward nudges it by 0.1 world units along its local axes. Bake decal at view center uses the frozen projector on the selected mesh. Release view decal projector returns to camera tracking. The pose is session-only.

Rotate decal projector positive or negative X, Y or Z in Ctrl+P turns a frozen projector by 15 degrees around its local axes. The position stays fixed.

Bake frozen decal projector requires a frozen pose and a selected source mesh. After baking, Select object parent returns to the source for another projection. Selection navigation does not change the scene.

Import decal PNG texture opens a PNG file for subsequent bakes. The importer accepts grayscale and color images, including Adam7 interlaced images up to 1024 pixels per side and 8 MB. Decal textures are embedded in baked meshes. Failed imports leave the previous selection intact.

Import particle sprite PNG in Ctrl+P assigns an embedded image to the selected emitter, up to 256 by 256 pixels. Clear custom particle sprite restores the procedural choice. Toggle particle sprite also clears the custom image. Scene format 39 stores the image and older scenes retain their procedural sprites. The Windows preview uses the shared texture upload cache.

Custom sprite tests check invalid image data, size limits, prefab hashes and runtime texture identity. The Windows sprite smoke test checks visible colored pixels from a custom texture.

Scene format 40 stores each distinct particle sprite image once and references it from later emitters. Loaded emitters share the decoded pixels. Version 39 inline images remain supported. References must follow their image definition.

PNG imports validate chunk names and ordering, including consecutive image data, palette placement and transparency placement. Malformed files are rejected before texture creation.

Scene.water_wave_at samples the existing WaterWaves field in each water object's local XZ coordinates. It returns transformed surface normals and depth at a supplied time. The local volume bottom remains at Y = -1. water_at continues to query the flat surface. Wave settings are supplied by the caller.

water_wave_mesh samples the same wave field into an upward-facing grid with analytic normals. The caller selects 1 to 128 segments per side. The mesh is a transient rendering result and does not retain the planar water identity.

The Windows editor can preview a selected water surface with Toggle selected water wave preview in Ctrl+P. The preview uses the scene wave field and a transient 24-segment grid. It stops on edits, undo, redo and Play. The scene retains its planar water identity and the preview settings are not saved. The default Windows water preview is translucent and does not cast a shadow.

PlaySession uses the scene wave field for water queries. Wave time advances only by successful fixed simulation ticks, including explicit paused steps. Session callers can replace the wave field without changing the scene. The runtime exposes the wave field and time for rendering integrations. Full fluid simulation remains open.

The Windows play and exported-player renderer samples the play session's wave field and simulation time. Visible water instances share one transient local mesh per draw. Pausing freezes the waves and stepping advances them. The default surface is translucent and does not cast a shadow.

WaterSurfaceIndex snapshots water transforms for repeated queries. Rebuild the index after moving water objects or their parents. The index preserves the same hit selection as direct scene queries. Run cargo run --release -p gana_core --example water_bench for a synthetic comparison.

A local Windows release run of water_bench with 400 water objects and 500 queries measured 28.798 ms for direct scene queries, 0.046 ms to build the index and 0.215 ms for indexed queries. This synthetic workload uses a linear scan of cached water surfaces and includes result collection. It does not measure rendering or spatial partitioning.

PlaySession caches water transforms for repeated queries. Dynamic bodies are restricted to leaf roots. If a water object is itself dynamic, queries use live scene transforms instead.

PlaySession.set_body_buoyancy can override buoyancy and drag for dynamic boxes during play. The solver samples the vertical center segment against the union of water volumes and estimates submerged height. This approximation has no fluid forces on rotation.

Scene format 41 stores optional box buoyancy settings. Older scenes load with buoyancy disabled. Linked prefab collider hashes include the settings when present. Play sessions initialize their buoyancy settings from the scene.

WaterSurfaceIndex.submerged_fraction clips segments against finite water volumes and merges overlapping intervals. Vertical local segments use an exact wave height. Other segments use 16 subdivisions and bisection to approximate wave crossings. Box buoyancy uses this fraction, including when the box extends below the water volume. Narrow crossings between samples can be missed.

Windows water defaults to 0.65 opacity in the rendering pass. Explicit object material overrides retain their own opacity. Water is sorted with other transparent objects and the default surface does not cast shadows. Object-center sorting can still produce artifacts at intersections. Depth-aware refraction remains open.

The Windows water shader uses a dielectric Fresnel approximation with a 0.02 normal-incidence reflectance. Viewing angle increases the default opacity toward grazing angles. The shader uses the existing analytic sky and ground lighting. Explicit zero and full opacity remain unchanged. Screen-space reflections and depth-aware refraction remain open.

Scene format 42 optionally stores a validated water wave field shared by the scene. Older scenes use the gentle preset. World splitting preserves the field in global scene data. Wave directions are normalized on input.

Ctrl+P provides gentle, rough and flat water presets plus wave height and speed adjustments. These controls edit the shared scene field, support undo and redo, and affect both editor preview and play. PlaySession can still override its field without changing the scene.

Water wave transforms can scale wavelengths together or rotate all directions in the local XZ plane. The core validates the resulting field before an editor change is committed. Invalid scales and rotations leave the original field unchanged.

The editor can select, add and remove individual waves in the shared field. Amplitude, wavelength, speed, direction and phase edits validate the complete field and support undo. Wave selection is session-only. The field holds up to 16 waves.

The Windows water inspector exposes the same scene-wide wave controls and selected-surface preview.

Water previews can pause and step by 1/60 second without changing the scene. The Windows preview timer stops while paused.

The Windows water pass copies the opaque viewport into a reusable floating-point texture before transparent drawing. The water shader offsets the sample by the eye-space normal, up to eight pixels. It composites the captured color with the shaded surface. Explicit zero and full opacity bypass refraction. If capture is unavailable, water uses ordinary alpha blending. The copy includes on-screen opaque geometry only. Transparent objects behind water, off-screen content and intersecting surfaces can produce artifacts. This is a screen-space approximation, with no depth-aware ray tracing or screen-space reflections.

The pass also copies the opaque depth buffer. A displaced sample closer than the water fragment falls back to the undisplaced pixel, reducing foreground bleeding. This compares depth at the current water fragment and can reject valid samples on steep surfaces. It does not trace a refracted ray.

Windows water also marches a reflected view ray through the captured opaque depth buffer for up to 16 samples. A depth hit samples the captured color and blends it using Fresnel, distance and screen-edge confidence. Misses retain analytic environment lighting. Reflections are limited to visible opaque geometry and transparent water with a successful capture. The approximation can miss thin surfaces and cannot reflect off-screen objects.

The Windows water reflection smoke includes a synthetic release benchmark of 30 synchronized full draws after 10 warmup draws. One local 1184 by 741 window run measured 0.717 ms per draw with the reflection strength at zero and 0.633 ms at one. This short run is noisy and does not establish a performance improvement. Run cargo run --release -p gana_editor -- --water-reflection-smoke-test to repeat it on the target machine.

Water reflection sampling follows the viewport settings. Render scale at or below 0.8 uses eight samples. Otherwise FXAA low uses twelve and the remaining settings use sixteen. All budgets cover the same maximum ray distance. The performance, balanced and quality presets select eight, twelve and sixteen samples respectively.

## Authored scene camera

Scene format 43 stores one optional world-space camera pose in the global scene data, including streamed world bundles. The runtime exposes its validated pose without changing the player camera. Editor commands capture and view the pose. Camera selection and animation remain future work.

CinematicTimeline encodes a versioned text document containing duration, UTF-8 marker names encoded as hex and an embedded camera sequence. Decoding accepts LF and CRLF and validates size, names and times. The document is limited to 32 MB.

Cinematic playback emits markers at time zero on its first positive advance. Seeking emits no markers and suppresses the initial cue. Loop boundaries emit the end markers followed by the next loop's zero-time markers.

Scene format 44 can store an optional cinematic document in global scene data. Core checks its size, encoding and header. Runtime decoding validates the full timeline. Streamed world cells keep the document in the global scene only.

PlaySession decodes the optional scene timeline on creation and rejects invalid data. start_scene_cinematic starts the validated track explicitly. Streaming rejects cinematic documents in cell payloads.

The PlaySceneCinematic graph node requests the bound timeline on an execution link. Session simulation applies requests at the end of the triggering tick and advances through any remaining ticks. Graph attachment rejects the node when the scene has no timeline.

Cinematic marker crossings dispatch a graph event on the simulation tick that crosses them. Equal-time markers each dispatch once. Seeking does not dispatch markers. Graph events can still be drained independently from the cinematic event queue.

Named cinematic graph events use a stable 64-bit FNV-1a hash of the UTF-8 cue name. Names are case-sensitive. Renaming a cue requires updating the graph binding. Hash collisions are possible.

Localization catalogs have a deterministic versioned text codec with bounded entries, rules and UTF-8 values. The decoder rejects duplicate records. Locale tags and plural rules remain explicit.

Scene format 45 stores an optional localization catalog in global scene data. Core checks size, encoding and header. Runtime validates the full catalog. World cells reject global catalogs.

UI document version 2 stores optional translation keys on labels and buttons. UiTree resolves them against a catalog while retaining authored text for missing keys. Locale changes preserve focus and visibility. Version 1 documents remain readable.

PlaySession loads the scene catalog and starts in its fallback locale. set_locale updates UI text in place and preserves graph visibility. Invalid changes leave the previous locale active.

Visual graphs can request a declared locale using its normalized 64-bit identifier. Session attachment validates references and applies changes after successful simulation. Multiple requests in a step use the last executed request.

The localized_ui project template constructs a catalog, UI document and executable graph in a standalone project.

The plugin host closes command registration after initialization. The inspection example lists commands and invokes only an explicitly selected command.

Package verification rejects duplicate manifest keys, unsafe cross-platform paths, case collisions, encrypted entries and symbolic links before checking file hashes.

An explicit startup option installs a process-wide panic hook that writes a bounded local report and calls the previous hook. Backtraces are separately opt-in.

Session heartbeats cannot revive timed-out connections. Disconnected slots remain reserved until the reconnect deadline, and stale connections cannot release them. Tick the host to collect expiry events before admitting a new connection.

The headless runner loads a scene into PlaySession and advances fixed ticks without a renderer. It drains event queues each tick. Network admission and remote clients are not part of this runner.

SnapshotSender pumps one acknowledged snapshot at a time into a bounded reliable window. SnapshotReceiver reassembles and applies it before returning an application acknowledgement. Callers must authenticate peers and route reliable payloads.

ServerPeers binds a UDP socket and routes bounded traffic to externally authenticated connections. Admission requires a verified address and a fresh unpredictable session ID. The transport does not provide encryption or cryptographic packet authentication.

ServerPeers can pump a SnapshotSender for a specific connection. Application acknowledgements are routed back to that sender by the caller.

NetworkInput encodes a sequence, quantized movement and button edges. InputInbox rejects excessive sequence gaps, ignores old samples and expires held movement after a bounded number of server ticks.

PlaySession::advance_network_tick accepts validated world-space input for one fixed tick. It uses the same simulation path as local play and rejects paused or invalid input.

PlayerAuthority owns one PlaySession and an input inbox. A successful fixed tick advances the processed input acknowledgement and exposes the resulting character state. Multiple players in a shared collision world still need a world coordinator.

PlayerSnapshot serializes tick, processed input, position, vertical velocity and grounded state. It rejects nonfinite values and preserves local character configuration when applied.

PlayerPrediction quantizes input before local simulation and rejects stale authoritative ticks. Reconciliation replays unacknowledged inputs using the caller's deterministic movement step.

A loopback integration test sends predicted inputs through the UDP router, advances authority and reconciles returned player snapshots. It covers one player in an isolated scene.

MultiplayerWorld steps each character against the same start-of-tick scene collision state, then advances the shared scene once. Characters do not yet collide with each other. World graph events run once per tick.

Shared world ticks dispatch generic graph interactions in player ID order. WorldStep identifies the players whose interaction edges were consumed. Directional object and audio targeting remain separate.

MultiplayerWorld accepts validated per-player view directions for interaction raycasts. Visible, reachable objects receive graph and audio interactions. View direction is supplied by the server caller and is not yet in NetworkInput.

PlayerCommand adds bounded quantized yaw and pitch to NetworkInput. MultiplayerWorld accepts a view only when the associated input sequence is newer.

MultiplayerServer coordinates ServerPeers and MultiplayerWorld. It routes sequenced commands and queues each connected player's own snapshot. Callers provide authentication and schedule polling and fixed ticks.

RemotePlayerBatch carries up to 40 independent player samples for a single tick. Each packet fits the current unreliable transport payload limit. Duplicate IDs and invalid values are rejected.

RemotePlayerTracks maintains bounded interpolation histories per player. It ignores stale samples independently and limits extrapolation through PoseInterpolator. Removing departed players is explicit.

MultiplayerServer can queue remote player batches for a caller-selected interest list. It excludes the recipient and deduplicates IDs. Unreliable queue overflow is reported.

Reliable RemoteRosterEvent messages track interest membership. RemoteRoster gates unreliable samples by membership and admission tick, preventing late packets from reviving departed tracks. Server roster changes retry when the reliable queue is full.

A synthetic Windows release benchmark on the local development PC ran 120 ticks in an empty scene including input ingestion and world stepping. Observed averages were 0.026 ms for 128 players, 0.100 ms for 512 and 0.213 ms for 1024. These single-run CPU measurements exclude networking, rendering, terrain and scene complexity.

Optional player collision boxes use a shared start-of-tick broad phase and exclude the moving character. Simultaneous moves use the same prior positions. This does not resolve existing overlaps or guarantee crowd separation.

Shared-world ticks reuse one dynamic collision query cache for all players before advancing scene physics.

Server peer diagnostics expose transport counters for the current connection generation. RTT is available after acknowledgment samples arrive.

MultiplayerClient routes local snapshots and reliable roster events, and applies remote batches to roster-gated interpolation. The caller establishes the session and schedules polling.

A disconnected player's input and view are cleared immediately. A new authenticated connection retains the character and starts a fresh input sequence.

The client checks view validity and queue capacity before advancing prediction history.

Idle client keepalives carry transport acknowledgments and refresh the server session timeout.

Explicit player removal releases the session slot and removes the character without waiting for reconnect expiry.

MultiplayerRunner uses the fixed clock to bound catch-up work and returns each simulated tick's results.

The server replaces an unsent local player snapshot with the newest one, keeping the best-effort queue bounded under load.

Each remote interest update replaces unsent remote batches for that recipient. The local authoritative snapshot remains in its own stream.

Duplicate or out-of-window datagrams do not refresh the server's session timeout. This replay handling does not provide cryptographic authentication.

Viewport instance groups and transform buffers include all material override factors in their keys.

The viewport visibility hierarchy checks asset bounds and rebuilds when a mesh changes under an existing ID.

The viewport occlusion grid accepts opaque untextured static meshes. It covers only cells fully inside projected triangles and keeps near-plane intersections visible.

Editor and play views use the same conservative occlusion pass. Shadow submission remains independent.

Occlusion statistics reset each frame and report the selected source count and submitted mesh triangles.

Dense static occluders sample at most 2048 triangles per source. Missing coverage remains visible.

Built-in cubes share a cached face-normal mesh for opaque instanced viewport draws. Individual drawing remains available as a fallback.

Opaque built-in cubes also share instanced shadow submissions.

The instancing benchmark alternates draw modes and reports synchronized frame-time percentiles.

Instancing diagnostics distinguish shadow submissions within per-frame totals.

Instance buffers are released when their source mesh leaves the scene. Remaining buffers are still subject to the cache budget.

Instancing benchmarks emit validated JSON with scene, viewport, driver identity and synchronized frame percentiles for regression checks.

## Viewport world transforms

The viewport reuses immutable world-transform snapshots while object IDs, order, parents and local poses are unchanged. Metadata edits do not invalidate the snapshot. Invalid hierarchy changes leave the last valid cache intact and return an error. The cache scans for changes and recomposes only changed poses and their descendants. Structural changes rebuild the hierarchy. Updating a pose still copies the transform snapshot to preserve existing readers. The synthetic benchmark is available through `cargo run --release -p gana_core --example world_transform_bench -- 10000 50`.

The transform cache reports whether its latest resolution reused a snapshot, updated affected objects, rebuilt the hierarchy or rejected an invalid scene.

Visibility tree refits track affected ancestors with reusable generation marks and update them bottom-up. A generation wrap clears the marks. Full rebuilds still occur when the existing refit limit or changed-object threshold is reached. The manual synthetic benchmark is `cargo test --release -p gana_editor sparse_refit_benchmark -- --ignored --nocapture`.

The visibility cache reuses candidate indices for an identical frustum until a tree refit or rebuild. Camera changes invalidate the query. A manual synthetic benchmark is available with `cargo test --release -p gana_editor stationary_query_benchmark -- --ignored --nocapture`.

Visibility candidate snapshots are reference counted on the editor thread. Stationary frames share the same indices without copying them; a refit, rebuild or changed frustum replaces the snapshot.

The viewport skips world drawing when transform validation fails and keeps editor controls available for repair. The Windows `--invalid-hierarchy-smoke-test` checks rejection and recovery. Player rendering also reports invalid transforms.

Hierarchy validation identifies duplicate IDs, missing parents, cycle members and overflowing world transforms. The viewport displays the validation message for repair.

The Windows editor offers session-only adaptive viewport resolution. It uses completed GPU world and post timings once per sample, targeting 16.67 ms with a 0.5 minimum and the authored render scale as its ceiling. Resizing resets the controller. Unsupported GPU timing leaves the authored scale unchanged. Exported players do not use this preview.

The editor adaptive preview can target 30, 60 or 120 FPS. Changing the target resets timing history. These are GPU budgets and do not guarantee the requested game frame rate.

The viewport shows the adaptive scale and FPS target, or reports missing GPU timing or render-target support. This status is visible even when the diagnostics overlay is off.

The Windows editor requests repaint frames while adaptive resolution or viewport diagnostics is enabled so delayed GPU queries can complete even with a stationary camera. The timer stops when both are disabled.

Animation state machines can opt individual transitions into normalized phase synchronization. The destination starts at the source phase mapped to its own duration. Seeking does not replay skipped events. Synchronization is disabled by default.

Root motion samples the requested local joint without allocating a full skeleton pose. Joint sampling scans the clip tracks and uses the same interpolation as full-pose sampling. A manual release benchmark is available with `cargo test --release -p gana_core joint_sampling_benchmark -- --ignored --nocapture`.

AnimationPlayer::advance_with_root_motion returns rigid displacement and crossed events together. Looping, reverse playback and once-mode endpoints are supported. Failed extraction leaves playback unchanged.

AnimationPlayer::sample_in_place holds the selected root's translation and rotation at the clip origin while preserving animated scale and child joints. Apply extracted root displacement separately to the character transform.

Stationary root motion requests return exact identity after validating the sample, avoiding accumulated floating-point drift when playback is paused.

AnimationMachine::sample_in_place removes each clip's root travel before blending poses, preserving authored root origins across transitions.

Character::step_with_displacement accepts world-space horizontal motion for animation-driven locomotion. It uses the existing collision, slope and gravity handling. The caller converts root motion to world space and owns rotation.

Character::step_with_root_motion rotates local displacement by the actor facing and uses collision-aware horizontal movement. Gravity controls height and the caller owns rotation.

An integration test advances a looping animation, dispatches its events, samples an in-place pose and applies motion through character wall collision.

Run cargo run -p gana_runtime --example root_motion_walk for a headless example of looping animation, event delivery, in-place poses and collision-aware root motion. The character stops at the wall while the animation continues.

Root motion loop tests cover turning clips, verifying that successive translations are rotated by the accumulated orientation and reverse motion cancels the forward transform.

AnimationMachine::advance_with_root_motion emits destination-state motion and events during fades. Source motion is suppressed. Failed extraction leaves the state and triggers unchanged.

AnimatedCharacter couples state-machine root motion, collision-aware movement, facing rotation and in-place poses. A failed step restores playback and leaves the character unchanged. Crossfades use destination motion and events.

The root_motion_walk example uses AnimatedCharacter to advance a state machine and return an in-place pose and events after collision-aware movement. Its facing is updated by root rotation after each successful step.

Retargeter::by_joint_name maps identical case-sensitive joint names and leaves unmatched target joints at rest. Explicit index mappings remain available for differently named rigs.

Retargeter::from_joint_names resolves explicit source and target names and rejects missing names or duplicate targets.

Retargeter::apply_with_root_translation optionally transfers one mapped root's displacement with explicit scale and parent-space alignment. Default retargeting preserves target translations.

FacialAnimator plays morph weight clips with looping or clamped playback, snapshot crossfades and named expression overrides. Its weights feed morph_vertices before skeletal deformation.

morph_and_skin_vertices applies facial morphs in bind space before the skeletal palette transforms them. A test verifies the order with a scaled and translated joint.

FacialAnimator accepts imported default weights and can fade back to them when playback stops.

FacialAnimator::seek supports clip scrubbing, wrapping looping clips and clamping one-shot clips. Seeking cancels a fade and preserves expression overrides.

Run cargo run -p gana_runtime --example facial_animation to scrub a named facial clip and apply its weights through the morph and skinning pipeline.

Facial rig construction rejects empty or duplicate target names, duplicate clips and mismatched weight counts. Interrupted fades snapshot the current animation weights to preserve continuity.

The Windows character preview has a clickable timeline and comma/period frame stepping at 30 Hz. Seeking pauses playback and clamps to the clip endpoints.

Character preview supports 0.25x through 4x playback. Use minus and plus to change speed; the current rate appears above the timeline.

The character preview timeline supports captured mouse dragging. Dragging beyond either edge clamps to the clip endpoint, and releasing or losing capture ends the drag.

The character preview smoke test exercises seeking, stepping and speed changes before rendering the animated mesh.

Press L in character preview to toggle looping. One-shot playback holds the final pose and restarts from the beginning when played again.

Character preview provides clickable slower, faster and loop controls alongside the timeline. Keyboard shortcuts remain available.

Character preview displays the selected take name and its position in the clip list. Click the frame-step buttons to move backward or forward by 1/30 second.

Character preview can display projected skeleton links and joint markers over the mesh. Press B or click Bones to toggle the overlay. The overlay follows the sampled pose and remains visible through the mesh.

Click a joint marker in the character skeleton overlay to inspect its name. Selection follows the joint during playback and clears when the overlay is hidden.

With a skeleton joint selected, X, Y and Z apply a temporary 5-degree local rotation. Hold Shift to reverse and press R to reset the selected joint. Overrides remain in the preview while scrubbing and are discarded when it closes.

Character preview keeps up to 128 temporary joint edits. Ctrl+Z and Ctrl+Y undo and redo rotations and resets. Editing after undo clears the redo history.

JointRotationOffsets stores named local rotation offsets in a bounded versioned document. Decoding validates names, duplicate records and quaternions.

Character preview can export rotation offsets by joint name and load them into a matching rig. Unknown joint names reject the entire load without changing the preview.

In character preview, Ctrl+S saves named rotation offsets to a .gana-offsets document and Ctrl+O loads them. Unknown joint names reject the load. The source glTF remains unchanged.

Loading an offset document creates one undoable action across all affected joints. Undo and redo apply the group together and re-evaluate the preview once.

Character preview also exposes Save offsets and Load offsets buttons for the named joint-offset document dialogs.

The preview shows Saved or Loaded beside the offset controls. Editing, undoing or redoing offsets clears the confirmation.

Animation clips can bake named local rotation offsets into rotation keys and cubic tangents. Joints without rotation tracks receive a constant rest-relative rotation track, and clip events are retained.

Skeletal clips can be encoded and decoded as versioned Gana animation documents. The format preserves indexed joint tracks, interpolation, cubic tangents and events. Joint indices refer to the source skeleton order; a matching rig is required. Documents have size, key and event limits.

Character preview exports the selected skeletal take with the current local joint offsets baked into a .gana-animation document. Export leaves the source unchanged. Morph animation is not included.

Preview exports bind animation documents to ordered joint names, parents and local rest transforms. Loading a bound document requires an exact match. Retargeting different rigs is a separate operation.

Load clip adds a bound skeletal animation as a session-only preview take. It clears active offsets as one undoable edit to avoid applying them twice. Invalid or mismatched documents leave the preview unchanged.

Remove clip deletes only a loaded session take. Original imported takes and files remain intact. Remaining clip indices are adjusted before previewing.

Character preview supports a session-only in and out range for looping. The timeline displays its markers, and switching takes clears the range.

Frame stepping in character preview selects the next or previous 30 Hz grid boundary from arbitrary seek times. Endpoint steps clamp to the take duration.

Home and End seek to the full take endpoints and pause playback without changing loop markers.

Preview bracket keys jump to the loop markers, falling back to full-take endpoints when no range is set.

Animation event documents store named, timed events in a versioned bounded format. Applying a document validates every event against the clip duration and leaves the source clip unchanged on failure.

Character preview can add named events at the playhead, seek between event times and remove an event at the playhead. Event edits share undo and redo with joint edits and are included in exported skeletal clips.

Character preview saves and loads .gana-events lists. Loading validates the complete list against the selected clip and records a single undoable edit.

Event renaming preserves the event time and participates in shared preview undo. Removing a session take prunes its event history and updates remaining clip references.

Preview navigation distinguishes equal-time events. Move retimes the selected event to the playhead and records the change in undo history.

Clicking a preview timeline event marker selects and seeks to its event. Repeated clicks cycle events sharing the same marker pixel.

Character playback reports the last crossed skeletal event. Loop boundaries use runtime event traversal and include events at the loop in point on each wrap. Scrubbing clears the notification.

The character preview event monitor retains the latest 64 crossed events and displays the most recent six. Seeking and changing takes clear the log.

Animation clips support immutable local rotation key insertion and replacement. Existing cubic tangents are retained and newly inserted cubic keys use zero tangents. Missing rotation channels start from the joint rest pose.

Character preview can create a session take with the selected joint's local rotation keyed at the playhead. Other pending joint offsets are baked into the new take. The original take remains unchanged.

Session takes accept repeated joint keys in place. Key edits retain the previous clip and joint offsets for undo and redo, while imported source takes remain unchanged.

The character timeline shows selected joint rotation keys along its lower edge. Shift+comma and Shift+period seek to the previous and next key without wrapping.

Rotation keys can be moved or removed immutably. Edits preserve tangents, events and clip duration, and reject time collisions or removal of the only channel key.

Click a selected joint's timeline key to select it. In session takes, Ctrl+M moves the key to the playhead and Ctrl+Delete removes it. Both operations support undo and redo.

Ctrl+D copies the selected rotation key to the playhead in a session take. Cubic tangents are retained and duplicate key times are rejected. The copy participates in undo and redo.

Move, Copy and Delete buttons expose rotation key edits in the character preview. Buttons indicate whether a selected key belongs to an editable session take. Move and Copy use the playhead as their destination.

Rotation channels support immutable interpolation changes between step, linear and cubic. Key values, tangents and events are preserved. Cubic uses the stored tangents.

The preview Interp button cycles the selected session joint through step, linear and cubic interpolation. Changes participate in undo and redo.

Rotation channels can fit cubic tangents from neighboring keys. The fit aligns quaternion signs and projects derivatives onto the unit quaternion tangent plane.

Smooth fits cubic tangents for the selected joint in a session take. The operation is undoable and leaves the imported source unchanged.

A duplicate take retains the source morph reference and bakes pending joint offsets into a new session-only skeletal clip. The original remains unchanged.

Rename take edits the name of a session-only skeletal take and its exported clip. Names are validated and changes support undo and redo. Imported takes cannot be renamed here.

The Takes panel lists imported and session takes in pages of eight. Selecting a take pauses playback and resets the playhead and loop markers.

Two-bone IK supports a weight from zero to one, blending solved local rotations into the input pose and reporting the resulting target error. Invalid requests leave the pose unchanged.

Foot placement accepts a skeleton-space ground contact, surface normal, sole direction and height. It blends the two-bone solve and aligns the foot to the normal. Ground queries and world-to-skeleton conversion remain caller-owned.

Terrain foot placement probes vertically from the animated foot using cached terrain collision. It converts the contact and normal into skeleton space, supports object exclusion and leaves the pose unchanged on a miss. Skeleton transforms must have unit scale.

Terrain foot probes reject contacts above a caller-specified world-space slope limit. Rejected contacts leave the pose unchanged.

Foot locks retain a normalized world-space contact while planted and blend in and out over configurable times. A releasing lock finishes fading before acquiring a new contact. The caller supplies the planted state and ground contact.

A foot lock can apply its retained world contact to a configured two-bone chain as the actor moves. The caller provides a unit-scale skeleton-to-world transform and a skeleton-space pole.

Terrain foot probing can return a world-space contact without changing the pose. The contact can be passed to a foot lock before applying IK.

FootLock can update its contact state and apply IK in one frame. Failed application restores the previous lock and leaves the pose unchanged.

The optional foot plant detector uses uncorrected world-space sole velocity and contact height with separate enter and exit thresholds. A dwell time delays acquisition, and missing contacts release the plant.

FootPlantController combines detection, contact locking and IK. It uses the uncorrected sole position and restores detector and lock state if applying the frame fails.

The foot plant controller can query cached terrain, detect a plant and apply the retained contact in one call. The sole sample comes from the uncorrected animation.

BipedFootPlants probes both feet against the original pose and applies the two controllers in order. A failed solve leaves both controllers and the pose unchanged.

Sole samples can be derived from the uncorrected foot joint pose and its local sole offset. Single and paired terrain controllers accept pose-derived frames; both feet are sampled before correction.

AnimatedCharacter can advance root motion and movement, then apply paired terrain foot plants to the returned pose. Failed correction restores animation playback, character movement and facing.

Foot plant controllers expose detected plant state and the retained lock contact and weight. A releasing lock can remain visible after detection ends.

PlantedCharacterFrame includes each foot's detection and lock status after a successful character step.

Retargeter can transfer rotation channels into a target clip while preserving key times, interpolation, cubic tangents and events. Target translations and scales remain at rest. A constant translation channel preserves duration when needed.

Optional root translation retargeting scales and aligns displacement and cubic tangents. It preserves the target rest position and source clip duration.

Character preview can retarget all skeletal clips from an imported glTF character to the current rig by exact joint name. Unmatched target joints retain their rest pose. The operation preserves target proportions and does not transfer morphs or root translation. It creates removable session takes.

The character preview also offers root motion retargeting for a single matching root, using unit scale and identity alignment. Explicit scale and alignment remain available in the runtime API.

RetargetMap stores validated one-to-one source and target joint names in a versioned UTF-8 document. Resolution rejects missing joints.

Character preview can resolve a retarget map against both rigs before adding session takes. Explicit mappings can also transfer root motion through the runtime API.

The editor can export a target-rig mapping template with identical names in both columns for manual source-name editing.

FacialExpression stores bounded named morph weights in a versioned document. FacialAnimator resolves all names before replacing overrides, leaving playback unchanged on failure.

Character preview applies named facial expressions over sampled morph weights. Unknown or ambiguous names leave the preview unchanged. Expression changes participate in undo and redo.

Character preview provides a paginated facial target picker with weight adjustments and override reset. Changes share the preview undo history.

MorphAnimation supports immutable weight-key insertion and replacement. Replacement retains cubic tangents; inserted cubic keys use zero tangents.

Keying a facial expression creates a session take with a copied skeletal clip and a keyed morph animation. Shared session morphs are released when their last take is removed.

Morph animation documents store named channels, interpolation and tangents. Loading reorders channels to the destination target names and rejects incompatible rigs.

CharacterTake packages a skeleton-bound clip and optional named morph animation in a bounded versioned document. Both parts are validated before preview import.

CharacterTake samples skeletal and morph tracks together, holding the shorter track at its final key. The take duration is the maximum track duration.

CharacterTakePlayer advances one clock over the longer track and delivers skeletal events. A failed sample leaves playback unchanged.

CharacterTakePlayer can morph and skin a mesh in one transaction. Invalid mesh inputs leave the playback clock unchanged.

CharacterTakeLod samples skeletal and facial channels together at distance-based intervals. Events advance every update. Reset the cache when replacing the take or rig.

Synthetic CPU benchmark: cargo run --release -p gana_runtime --example character_take_lod_bench. One Windows run on AMD64 Family 25 Model 97 (24 logical processors) used 128 joints, 16 morph channels and 2,000 frames. Full sampling averaged 7.626 us/frame, near LOD 7.796 us/frame and far LOD 1.905 us/frame with 500 samples. This measures CPU pose sampling only, without skinning, rendering or GPU work.

Navigation agents can track a moving target with a world-space replan threshold. Small changes accumulate against the last planned target, and obstacle revisions still trigger replanning.

NavCrowd exposes threshold-based target tracking per member. Other members retain their paths.

Synthetic target tracking benchmark: cargo run --release -p gana_runtime --example target_tracking_bench. One Windows run used a flat 33 by 33 heightfield and 200 alternating targets 0.1 units apart. Threshold 0 produced 200 replans at 5.588 us/frame, while threshold 0.25 produced one replan at 0.026 us/frame. The latter average includes frames that skipped planning. This measures CPU target updates only.

RouteNavigator pauses movement and waypoint waits. Resuming replans toward the current waypoint on the next update.

WaypointRoute can report arrival and departure indices alongside the current goal. A zero-wait waypoint may report both in one update.

RouteNavigator can return waypoint transitions with the agent state. Paused updates emit no transitions.

HearingSensor retains identifiable sound sources with age and relative strength. Caller-supplied attenuation reduces audible range, and invalid updates leave memory unchanged.

perceived_contacts combines sight and hearing memory by source ID. Visible contacts rank first, followed by age-discounted confidence with deterministic ties.

PerceptionSnapshot captures ranked contacts for a tick and supports validated visibility, evidence, confidence and age filters.

PerceptionBindings maps behavior names to validated queries. PerceptionBehaviorContext supplies one snapshot per tick and delegates action effects and cancellation to gameplay.

ReactiveSelector reevaluates branches in priority order each tick and aborts the previously running branch when selection changes. ReactiveSequence reevaluates guards and aborts a running child when a guard fails. Ordinary selectors and sequences remain memoryful.

ContactTracker retains a qualifying target within a configurable confidence margin, switches immediately to visible evidence and clears missing targets.

A runtime integration test drives a navigation agent through a perception-bound reactive tree. Losing sight cancels movement even while the sensor remembers the target.

BehaviorHistory records bounded changes between observed tick boundaries. It does not record intermediate transitions within a tick. Clear it when replacing the tree.

BehaviorTree exposes authored nodes and depth-first parent links for debugger views.

BehaviorTree encodes authored nodes in a bounded versioned text document. Decoding validates the hierarchy and starts with fresh execution state.

BehaviorCheckpoint retains tree execution state in memory and only restores against an identical authored definition. Gameplay must separately restore action side effects.

Behavior checkpoints can be exchanged as bounded versioned documents. Loading validates node state and retains the authored definition for restore matching.

BehaviorLod can capture and restore individual entity checkpoints without changing their scheduling tier or position. Gameplay action state remains the caller's responsibility.

GraphBehaviorContext reads named conditions from visual script numeric variables and delegates other callbacks. It can wrap a perception behavior context.

BehaviorMachine evaluates ordered guards and runs the active state's tree. A transition cancels running actions in the previous state. At most one transition occurs per tick.

BehaviorMachine encodes authored trees and ordered transitions in a bounded versioned document. Loading starts in the initial state and validates byte lengths and references.

BehaviorMachine checkpoints retain the active state and its tree state. Restore requires an identical machine definition and cancels the current state's actions.

Machine checkpoint documents retain the active state and its tree checkpoint. Loading validates that the checkpoint tree matches the active authored state.

BehaviorDocument validates edits before committing. It supports leaf insertion, branch reordering and subtree removal with an index map for editor selection.

BehaviorDocument inserts complete subtrees and moves children between branches. Invalid hierarchies leave the document unchanged.

BehaviorMachineDocument validates state and transition edits before committing. Removing a state removes incident transitions and remaps remaining indices.

BehaviorMachineDocument loads and saves authored machine files. Runtime machines can extract their authored definitions without execution state.

Local light selection is shared runtime policy. The Windows renderer supplies its frustum test and editor focus, while callers can use the same scoring and retention rules.

The Windows renderer resolves material factors and texture slots through the runtime's shared surface resolver. Object overrides retain source texture bindings.

An integration test connects visual graph variables, guarded AI states, perception and navigation, then restores a machine checkpoint after sight loss.

The Windows renderer and runtime share transparent object classification and transformed bounds depth for sorting. Object material overrides take precedence.

BehaviorMachineLod schedules guarded machines on fixed ticks. Per-entity checkpoints and removal preserve action cancellation semantics.

Synthetic CPU benchmark: cargo run --release -p gana_runtime --example behavior_machine_lod_bench. One local Windows run used 1,000 stationary machines over 600 ticks. Intervals [1, 1, 1] produced 600,000 actions at 0.059 ms/tick; [1, 4, 16] produced 121,508 actions at 0.017 ms/tick. This measures scheduling and trivial callbacks only. It excludes gameplay, rendering and physics. Repeat on target hardware before setting budgets.

SceneBehaviorMachines registers machines against stable object IDs and updates their world positions before scheduling. Removed objects must be explicitly unregistered.

SceneBehaviorDocument stores machine definitions keyed by stable object IDs in a bounded versioned sidecar. It validates references before instantiating scene machines.

SceneBehaviorMailbox supplies per-entity conditions and action completion to scheduled machines. It reports action starts and cancellations with a bounded queue and exposes dropped-event counts.

A scene behavior integration test loads an authored binding, schedules its machine, and verifies action start, cancellation and completion through the host mailbox.

SceneBehaviorMachines reuses validated world transforms and cached object indices. Reordered objects refresh the index mapping before scheduling.

SceneBehaviorMailbox synchronizes named graph conditions atomically for one entity. A scene integration test drives a state transition from a visual graph.

Synthetic CPU benchmark: cargo run --release -p gana_runtime --example scene_behavior_bench. One local Windows run used 10,000 static objects, 100 actors and 120 ticks. Full transform resolution and a rebuilt position map averaged 1.038 ms/tick; the warmed scene cache averaged 0.041 ms/tick. Both scheduled 6,690 actions. This excludes rendering, physics and real gameplay callbacks. Moving scenes may cost more.

SceneBehaviorDocument loads bounded files and validates scene references before saving. Invalid bindings leave the destination unchanged.

Scene behavior bindings can be copied for duplicated objects or remapped atomically when object IDs change. Collisions leave the document unchanged.

SceneBehaviorRuntime owns scene scheduling and the action mailbox. Named graph bindings synchronize before each fixed tick. Missing graph state is rejected before advancing.

PlaySession can opt into scene behavior scheduling on fixed ticks. It stages behavior state with the rest of the simulation, exposes the action mailbox to the host, and cancels running actions on detach. Gameplay action effects still require a host.

Graph behavior conditions have a bounded, versioned text codec. Names and exact float bits round-trip, with invalid slots, duplicate names and nonfinite thresholds rejected on load.

Scene graph binding documents persist condition mappings by entity ID. Loading validates references against the behavior document, and runtime replacement rejects unknown entities before changing active bindings.

A versioned scene behavior bundle stores machines and graph bindings together. Play sessions validate scene references and required graphs before attaching the bundle.

Player export can include a validated scene behavior bundle beside the scene. The Windows player loads the optional sidecar and attaches it to the play session. The normal editor export currently has no behavior authoring UI.

An optional timed-action host completes explicitly configured actions using fixed simulation time. Action generations prevent a restarted action from inheriting its previous timer.

Behavior bundles can include authored timed actions in version 2. Version 1 bundles still load, and running timers are excluded from authored configuration.

Asynchronous hosts can complete a specific action generation. A completion from a cancelled instance cannot finish a later action with the same name.

The streamed gameplay test now also runs a scene-bound behavior machine driven by visual-script variables and a timed action, alongside navigation, animation and physics.

The standalone player drains behavior lifecycle events and explicitly fails actions without a configured timed handler. Custom hosts can continue servicing the mailbox directly.

Bundle edits copy, remove and remap behavior and graph bindings together. Colliding ID remaps are rejected without changing the bundle.

Simulation schedulers can save and restore their tick, positions, tiers and due times with matching configuration and entity IDs. Invalid restores leave the scheduler unchanged.

Behavior checkpoints now include scheduler timing and all machine states. Restore validates the complete snapshot before cancelling active host actions. Host effects and timed action progress must be recreated separately.

Scene checkpoint files validate fixed-step settings, graph bindings and timed-action configuration before restoring machine and scheduler state. External action effects and elapsed timers are excluded.

An optional navigation host services named scene actions using registered navigation agents. It retargets, stops on cancellation and reports arrival or blockage through action generations. The caller applies agent positions to scene transforms.

Navigation agents can apply positions to visual-only root leaf objects in a play session. The batch rejects collision, terrain and water objects before making any changes.

An end-to-end test runs a scene behavior through navigation, applies the agent position to the play snapshot and verifies the next action starts at arrival.

Streamed worlds expose cumulative request, cancellation, load, unload and failure counts plus p50, p95 and maximum end-to-end latency over the most recent 256 loads.

The traversal benchmark reports recent streaming latency and request counts and verifies its load, unload and update totals against runtime metrics.

Versioned world changes store local transform overrides and apply them when cells load. Overrides must preserve cell ownership and remain within original catalog coverage; larger moves require rebuilding the catalog.

Version 2 world changes record source transforms and reject conflicting base edits atomically. Version 1 files remain readable without source conflict checks. Full bundle validation can check modified cells before play.

World changes expose their affected cells and transforms and support explicit validated rebasing. Streaming overrides can be combined with serialized and decoded memory budgets.

Independent world change sets can be merged after validating the underlying cells. Conflicting edits are rejected without changing the destination.

World change audits collect errors for every modified cell, including unknown cells, without changing the base world.

A streamed world can explicitly replace persistent changes, validating affected cells before refreshing residents. Pending loads from the previous change set are discarded. The operation reads changed files on the calling thread.

Streaming tests cover disk changes during replacement and cancellation of pending loads from an older change set.

A synthetic benchmark measures transform override validation and application on a single cell. It reports object count, iterations and milliseconds per application.

World override validation computes single-cell coverage without copying assets into split scenes. It retains scene validation and checks root ownership and hierarchy overhangs.

World override application validates source transforms first and rolls back staged transform edits if coverage validation fails. This avoids copying the entire scene and its assets.

A synthetic Windows release run of the 4,096-object, 20-iteration world-change benchmark measured 5.429 ms per application before single-cell coverage validation, 3.961 ms after it, and 3.031 ms after in-place transform staging. Each number is one run and includes a base scene copy. Repeat on representative assets before generalizing.

A background audit checks changed cells without blocking the caller, exposes progress, and supports cooperative cancellation between cell reads.

Persistent transform edits support bounded undo and redo. History checks for intervening edits and validates the source cell before applying a change.

Multiple transforms in one cell can be validated and recorded as a single undoable edit. Duplicate IDs and conflicting history changes are rejected atomically.

World edit history limits both groups and total stored transform edits. Undo and redo depths are available to callers.

WorldChangeHistory::set_world_transforms stages edits across cells as one undoable group. Invalid updates leave the original changes and history untouched. Undo and redo check every affected object for conflicting edits and restore overrides on validation failure. Validation loads one cell at a time. Staging currently clones the persistent change map.

Single-cell transform edits stage only that cell's overrides. The global change limit remains enforced before committing the validated cell, reducing copying when editing many cells.

StreamedWorld can apply grouped edits, undo and redo with a shared history. The history and change set are staged until the live refresh succeeds. A failed refresh preserves both, and unchanged edits avoid refreshing.

Live history transactions compare override sets and refresh only affected cells. Explicit replace_changes still validates the full change set. Pending loads are cancelled when the active change set changes. Unrelated on-disk changes are detected when those cells are next affected or loaded.

StreamedWorld exposes its active overrides and can save or load a change file. Loading validates and installs the file before clearing the supplied edit history. Failed loads preserve the current session.

WorldChangePatch records per-object expected and replacement overrides between snapshots. Applying or reversing a patch validates affected cells and rejects conflicting values atomically.

StreamedWorld installs external patches after checking expected overrides and refreshing affected cells. Successful external installation clears local history; conflicts preserve the active world and history.

The world_edit_bench example measures synchronous edit and undo with preexisting overrides across a configurable number of cells. Run cargo run -p gana_runtime --release --example world_edit_bench -- 64 20. One Windows release run with 64 cells and 20 iterations measured 0.856 ms per edit and undo pair. The world is synthetic and no cells are resident during timing.

World patches can be saved and loaded in a versioned text format. Both override documents are bounded and validated. Decoding rejects unchanged entries and unsupported formats. Applying a loaded patch still checks expected values and cell coverage.

WorldChangePatch::then composes sequential changes, rejects incompatible overlapping values and removes changes that cancel. Cancelled entries no longer carry a precondition. Composition enforces file and change limits.

World patches expose affected cells and expected-value conflicts before application. Conflict inspection compares stored overrides; source-file validation still occurs when applying the patch.

WorldPatchValidation checks a patch against a snapshot in a worker, reports cell progress and supports cancellation between reads. The returned candidate is not automatically installed. Check current state and revalidate before applying it to a live world.

PreparedWorldPatch binds a background-validated candidate to its source override snapshot. Installation rejects a changed live snapshot and rechecks affected files before clearing history. File checks during installation remain synchronous.

The gana_world_patch binary supports inspect PATCH, diff BEFORE AFTER OUTPUT, inverse PATCH OUTPUT, compose FIRST SECOND OUTPUT and apply BUNDLE CHANGES PATCH OUTPUT. Apply validates before writing the output. Run it with cargo run -p gana_runtime --bin gana_world_patch -- followed by the arguments.

WorldChangeLayers resolves named, ordered patches over a validated base. Layer changes are atomic and reject downstream conflicts. Disabled layers do not contribute to the resolved overrides.

World layer documents store a bounded base, ordered layer metadata and patches with byte lengths. Loading validates IDs, names and enabled dependencies before resolving the stack. Disabled layers are retained.

Live layer replacement checks the previous resolved overrides against the current world, refreshes affected cells and clears history only after success. Unchanged results preserve history.

World layers can be renamed or have their patches replaced. Patch replacement validates downstream dependencies before committing the stack.

The gana_world_layers binary can inspect, resolve, enable, disable and reorder saved layer stacks. It requires a world bundle to validate dependencies before writing output.

An enabled prefix of world layers can be baked into the base. Baking rejects disabled layers in the prefix and validates the remaining stack before committing. The layer CLI exposes bake BUNDLE LAYERS COUNT OUTPUT.

World layer stacks support insertion at a chosen index. The new order is validated atomically, including dependencies on subsequent layers.

WorldChangeLayers::apply_edits stages ordered operations and validates the final stack once. Intermediate dependency conflicts are allowed, and any failure leaves the original stack unchanged.

WorldLayerValidation resolves layer edit batches in a worker with progress and cancellation between layers. Prepared results can be committed only to the original stack snapshot. Base validation and individual layer reads are not interruptible.

StreamedWorld installs prepared layer results and stack metadata together after checking both snapshots. A failed live refresh leaves the stack and history unchanged.

WorldLayerHistory groups layer edits for undo and redo. It bounds entries and serialized document size, rejects divergent stacks and revalidates files before restoring snapshots.

Live layer edits, undo and redo stage layer history and refresh the world before committing. A changed resolved world clears transform history; metadata-only edits preserve it.

The streamed player exposes layer loading, batch editing, undo, redo and
background validation against the same source catalog as collision streaming.
Prepared edits are recorded as one bounded layer-history entry before live
installation. A stale result, history budget failure or failed world refresh
leaves the stack and histories unchanged. The host waits for a scene sync before
advancing play. Layer-aware checkpoints store names, disabled patches and
resolved play state in one checksummed slot. Restore validates the layer
document against the source catalog and checks its resolved overrides against
the play payload before installing either. Legacy checkpoints remain readable
and clear the active layer stack. Successful restores clear both undo histories.
The combined payload is subject to the existing 16 MiB save limit.

The standalone headless layer script schedules atomic edit blocks, history
operations, assertions and optional checkpoint round trips at fixed tick
boundaries. Each event completes streaming synchronization before the next
event. The script clock remains monotonic when a checkpoint restores play
state. Scripts stop on the first error and retain earlier successful events.
See the [player guide](standalone-player.md) for the bounded format.

The world_layers_bench example compares atomic batches with individual layer toggles on independent synthetic cells. One Windows release run with 8 layers and 3 iterations took 3.677 ms in batches and 27.818 ms individually. Run cargo run -p gana_runtime --release --example world_layers_bench -- 8 3. Timings include synchronous file validation and vary by machine.

The layer CLI supports enable-many and disable-many with comma-separated IDs. It validates the whole batch before writing the output.

TerrainSurfaceIndex snapshots transforms for repeated terrain raycasts against an immutable scene. Vegetation scattering uses deterministic global grid sites, weighted species, minimum spacing, slope checks and a caller-supplied density mask. Adjacent regions agree at their borders. Spacing competition occurs before terrain sampling, so rejected sites can leave gaps.

A synthetic Windows release run of terrain_sampling_bench with 16 terrains and 1,000 rays measured 1.630 ms for scene queries and 0.163 ms using a reused index. The indexed timing includes construction and result comparison. Repeat on representative terrain before generalizing.

VegetationLod uses stable site thresholds to reduce density with distance to the nearest observer. VegetationStream bounds resident CPU chunks and stages new generation before evicting old chunks. Terrain edits require explicit invalidation. Rendering and GPU instance streaming remain open.

VegetationProfile stores validated scatter settings, species weights and distance settings in a bounded versioned document. Loading a profile recreates the same placement rules. The runtime can initialize a stream from it.

The vegetation_stream_bench example measures synthetic filtering and cache updates. One Windows release run with 1,497 instances and 10 iterations measured 0.459 ms for individual filtering and 0.324 ms for batch filtering. Generation took 1.546 ms and a repeated update took 0.030 ms. Repeat on representative scenes before generalizing.

VegetationStream::update_budgeted limits newly generated chunks per call and prioritizes nearby chunks. The update reports pending desired chunks. A successful update evicts unwanted chunks even if replacements are still pending. Terrain-backed updates support the same budget.

RenderBatcher::build_vegetation maps species to scene mesh and material bindings, sorts stable site identifiers and splits instance batches. InstanceUploadTracker can compare these CPU batches across frames. GPU submission remains a separate integration.

A synthetic Windows release run of vegetation_stream_bench built batches for 1,497 instances over 10 iterations in 1.913 ms. This includes validation and sorting. Measurements vary by machine.

VegetationStream::invalidate_bounds evicts resident chunks intersecting a closed world-space XZ rectangle. Callers supply affected terrain or density bounds and regenerate through the normal update budget. set_profile preserves cached placements for distance-only changes and clears them when placement settings or species change. Automatic terrain edit notifications remain open.

VegetationStream::invalidate_terrain_grid converts inclusive sculpt bounds to world XZ bounds with a one-vertex margin for interpolation and normals. Tilted terrain uses the full permitted height range to conservatively include previous and current surfaces. Callers must forward terrain changes explicitly.

VegetationStream::sculpt_terrain stages a heightfield sculpt and invalidates affected chunks before installing the field. Failed edits leave both unchanged. Derived mesh, collision and surface indexes must be refreshed by the caller.

VegetationRenderCache prepares visible batches and incremental upload requests together. It keeps vegetation buffer history separate from ordinary scene buffers and preserves history on validation errors. Release returns removal requests for the graphics consumer. GPU submission is still the consumer's responsibility.

Scene format 46 embeds an optional validated vegetation profile. Older scenes load without one. VegetationStream::from_scene constructs the CPU stream from the saved profile using caller-selected residency limits. Species-to-mesh bindings and graphics submission remain separate.

Scene format 47 adds species-to-mesh bindings. Scene load and save validate species references, mesh existence and duplicates. VegetationRenderCache::prepare_scene uses the saved bindings with the mesh materials. Profiles may omit bindings for externally supplied rendering configurations.

SceneVegetation coordinates budgeted streaming against cached terrain collision surfaces and prepares render frames from saved bindings. PlaySession exposes explicit presentation updates so vegetation work stays outside fixed-step simulation. Graphics submission remains the caller's responsibility.

VegetationRenderCache::prepare_and_submit stages upload history until the graphics callback succeeds. On failure it records all possibly touched keys and requests full writes and stale-key removals on the next frame. Consumers should make writes and removals safe to retry.

VegetationDensityMap stores a bounded world-space grid with bilinear sampling and a versioned text format. Circular brush edits return interpolation bounds. SceneVegetation can sample the map and invalidate affected chunks after painting. Density maps remain separate files supplied by the caller.

VegetationDensityEdit records changed samples and interpolation bounds. Undo and redo validate grid geometry and affected values before changing any samples.

VegetationDensityHistory limits retained strokes and changed samples. It discards redo on a new stroke and rejects oversized strokes without changing the map.

SceneVegetation connects bounded density history to targeted chunk invalidation for painting, undo and redo.

VegetationDensityMap exchanges binary PGM masks with 8-bit and 16-bit inputs. Import takes explicit world origin and spacing and validates sample counts and ranges.

Vegetation stream metrics report resident chunks, instances, allocated instance capacity and cumulative successful generation. The synthetic benchmark checks budgeted convergence.

pack_instance_updates produces model and normal matrix payloads for changed ranges. It validates lengths, ordering and transforms before returning data.

InstanceUploadQueue drains validated packed updates within a byte budget. Consumers must submit each drained packet before continuing and handle device failure through resynchronization.

InstanceBufferDevice defines prefix-preserving resize, writes and idempotent removal. CpuInstanceDevice provides a bounded headless reference implementation. No graphics device is connected yet.

submit_instance_updates validates packed packets before device calls and removes obsolete buffers before allocating replacements. Device errors can leave partial submissions.

SceneVegetation::update_and_submit packs and submits saved scene bindings through the device contract. Failed submissions trigger full resynchronization on retry.

GlInstanceDevice accepts OpenGL 3.1 entry points from a current context. It preserves buffer prefixes on resize and retains old buffers on allocation failure. Tests use a mock GL API; a real context is still needed to validate driver behavior.

PlaySession can submit vegetation through an instance device and release tracked buffers with retryable error handling. Device calls remain explicit presentation operations.

Device-state invalidation forces complete writes on the next frame. Callers should release buffers on the old device if it remains usable.

The hidden-window Windows WGL smoke example allocates, writes, resizes and reads back an instance buffer. It passed on the local context. Run cargo run -p gana_runtime --example gl_instance_smoke on Windows.

MeshDrawData packs position, normal and UV vertices and groups triangle indices by material. Ranges use index units and retain triangle order within each slot.

GlMeshDevice owns budgeted vertex and index buffers. Replacement preserves the previous mesh on allocation failure. Context lifetime remains the caller's responsibility.

GlInstancedDraw submits indexed material ranges with per-instance transforms. Resource revisions invalidate cached vertex layouts even when OpenGL recycles names. Callers bind shader and material state.

The Windows WGL draw smoke compiles shaders, renders two instances and reads back their pixels and the gap between them. Run cargo run -p gana_runtime --example gl_draw_smoke on a supported driver.

Upload tracking and packing share batch key generation, including interleaved chunks and mirrored winding.

draw_batches validates resources and counts before issuing draws, binds each material range through a caller callback, and reports submitted work. The WGL smoke now exercises tracked uploads and batch drawing together.

The WGL draw smoke removes instance storage, verifies preflight failure, replaces mesh storage and resynchronizes instances. Pixel readback verifies the retained draw object uses the new resources.

The synthetic instance_upload_bench measures CPU tracking and packing only. A Windows release run with 10,000 instances over 20 iterations prepared 20,000,000 full bytes in 18.114 ms and 2,000 sparse bytes in 3.839 ms. Results vary by machine and exclude GPU submission.

SceneMeshCache retains immutable mesh sources and reuses uploaded buffers. It validates requested IDs before uploading and retains successful work on partial failure. Eviction is explicit.

PlaySession can build vegetation presentation batches without advancing a device upload history. This allows separate renderers to track their own buffers.

InstancePresentation owns one device and its upload history. Failed writes force a resync and release can be retried.

GlVegetationRenderer owns mesh and instance resources, prepares session vegetation, uploads changed data and draws material ranges. Shader and texture binding are supplied by the caller.

The WGL draw smoke now creates a saved vegetation scene, renders it through GlVegetationRenderer, checks pixels and verifies mesh reuse on the next frame.

SceneMeshCache can retain a configured set of mesh IDs. The vegetation renderer evicts meshes from prior scenes before new allocations, while keeping currently configured species across visibility changes.

Vegetation frames report mesh and instance payload bytes and resident mesh count, excluding driver overhead. The WGL smoke verifies allocation and release counters.

Scene mesh synchronization resolves requested IDs in one scene pass and rejects duplicates before uploads. Draw callbacks resolve material sources from the resident cache.

SurfaceTextureSet resolves material images into color, normal and data usage keys. Invalid references fail before GPU upload.

GlTextureDevice owns budgeted complete mip chains. Color uses sRGB storage while normal and data maps use linear storage. Failed uploads leave existing entries intact.

GlTextureDevice binds the five material maps in a fixed order, clears absent maps and restores active unit zero. Failed uploads may remain cached for retry.

The WGL draw smoke uploads and binds a green material texture and verifies the sampled pixel through readback.

GlVegetationRenderer can bind material textures through a caller-owned texture device. The shader callback receives map presence and factors. Material units are cleared after rendering, including on failure.

Texture retention releases unused usage variants and updates GPU payload accounting. Shared devices require the union of live keys.

The WGL smoke renders saved vegetation with a material texture, verifies green pixels and checks reuse of the mesh cache.

The runtime provides GLSL 330 instanced shaders with linear RGB output, directional GGX lighting, ambient, emission and material maps. Camera and lighting uniforms remain caller supplied.

GlMaterialProgram owns compiled shader programs and validates frame and surface uniforms. Material texture units match SurfaceTextureSet.

The WGL smoke compiles the shared material shader, validates light input and reads back a lit textured triangle.

GlVegetationRenderer::render_lit binds the shared material program, frame lighting and texture maps. It clears the program and texture units after rendering.

The WGL smoke draws saved vegetation through render_lit and verifies the lit texture pixels.

The material program requires a valid frame before surface binding. Invalid frame input invalidates previous frame state, preventing stale camera or lighting uniforms.

MaterialFrame can derive validated directional and ambient intensities from saved scene lighting. Exposure and environment reflections remain compositing responsibilities.

The shared shader uses scene sky and ground colors for hemisphere diffuse and a roughness-filtered environment reflection approximation. Frame inputs validate the environment range.

The WGL smoke checks red and blue environment lighting and confirms reflection strength changes metallic pixels.

MaterialLocalLights packs up to four selected points and four spots into validated shader inputs. Spot cone angles are converted to cosines.

MaterialLightSelector uses the existing visibility and retention scoring independently for point and spot lights. Selection history updates only after packing succeeds.

The material shader evaluates bounded point and spot lights with smooth radius falloff and cone attenuation. Frame binding resets light counts each frame.

The WGL smoke verifies point and spot contributions, radius and cone rejection, and clearing local lights on the next frame.

MaterialFrame::from_scene combines saved directional and environment lighting with view-selected local lights. Callers supply a conservative visibility test.

ToneMapper provides a validated CPU reference for exposure, color-ratio-preserving highlight compression and sRGB encoding.

Runtime shader compilation and linking share a helper that releases intermediate shader objects on failure.

GlHdrTarget owns RGBA16F color and depth storage. Resizing preserves the previous target on failure and validates the payload budget.

GlToneMapper is a context-owned runtime primitive that composites a GlHdrTarget through a fullscreen OpenGL pass. It applies the validated ToneMapper exposure and highlight curve, then either encodes sRGB in the shader or leaves encoding to the output framebuffer. The caller binds the destination framebuffer and viewport and schedules this pass. It does not yet replace the existing editor or player render paths.

Terrain material layers can include linear tangent-space normals and roughness maps. HeightField bakes these with the same paint weights and tiling used for color. Roughness source maps use the red channel, and the baked output uses the green channel of the packed material texture. Missing normal and roughness layers use a flat normal and 0.7 roughness. Chunk meshes share the baked textures and material bindings. Scene format 48 stores the source maps and continues to read earlier scene formats. Editor controls for authoring these maps remain open.

ContentCatalog indexes supported model, texture and WAV sources without decoding them. validate_content decodes one project-relative source and reports its dimensions or geometry or audio metadata, along with model compatibility notices. The existing model-only catalog remains available to the editor.

TextureMipStream retains a pinned 1 by 1 fallback and budgets decoded mip residency. Requests are prioritized per frame and evictions are reported to the upload owner. Source images and temporary generation buffers are outside the resident-byte budget. SurfaceMipStream connects material texture usage keys to projected-size requests. GPU upload and eviction remain caller-owned.

ContentAudit validates a catalog snapshot in bounded steps and retains per-source failures. TextureMipStream can select the finest level that fits alongside pinned fallbacks. Other requested textures can still compete for the remaining budget.

GlMipTextureDevice uploads individual resident mips as complete single-level OpenGL textures. Failed uploads preserve existing GPU entries and may be retried. Its budget covers steady-state RGBA payload, excluding driver overhead and the temporary replacement allocation. GlSurfaceMipStream coordinates ordered uploads and retries with the CPU stream. GlSceneRenderer::render_streamed accepts the matching device and stream, with projected UV tile sizes supplied by the caller. The existing full-chain path remains available.

The Windows runtime tone-map smoke test compares streamed and full-chain scene pixels after actual GPU uploads. It also checks the draw statistics.

TextureProjection estimates UV tile sizes from projected static bounds and global UV spans. It takes the largest estimate across instances sharing a mesh. Near-plane intersections use the full viewport. This is a heuristic and can miss locally dense UV islands. GlSurfaceMipStream can prepare visible batches from the projection and release textures no longer referenced by a scene. GlSceneRenderer::render_projected uses the same projection when binding mips.

CPU generation and GPU uploads accept count and byte budgets. One oversized mip can make progress when the byte budget is nonzero. A synthetic Windows release benchmark of 10,000 instances at 1920 by 1080 measured 0.754 ms cold and 0.743 ms warm mean over 30 updates. Run cargo run -p gana_runtime --release --example texture_projection_bench to repeat it. Results depend on hardware and scene complexity.

TextureProjection::update_detailed estimates local UV gradients per projected triangle. It uses full detail for near-plane crossings, degenerate projections and meshes exceeding the caller's triangle budget. Its perspective adjustment remains an estimate. GlSurfaceMipStream can resize the CPU and GPU residency budgets after pending uploads drain. Shrinking evicts least-recently-used fine mips and preserves pinned fallbacks.

A synthetic Windows release run of 10,000 instances at 1920 by 1080 measured 0.660 ms cold and 0.661 ms warm mean for bounds projection, and 0.724 ms warm mean for detailed projection of 10,000 triangles. The native pixel smoke also exercises the detailed projected rendering path.

Registering a new texture can reclaim older fine mips to make room for its pinned fallback. Registration checks total pinned capacity before changing a surface's residency. Evictions travel with the root upload so the GPU device can release the corresponding entries.
## Indexed texture mip products

The asset API can write a versioned, uncompressed RGBA8 mip archive and open a seekable reader using only its bounded header and checksum table. Individual levels are read and checked on demand. The stored source ID identifies the decoded base image, and the usage distinguishes color, data and normal filtering. Callers should compare both with the expected asset before reusing a cache product. Checksums detect corruption and do not authenticate files.

The runtime accepts a `TextureMipSource` and can use an `ArchiveMipSource<File>` without retaining the decoded base image. Failed reads preserve the current fallback and are available through `take_errors`. The caller owns archive creation, atomic replacement and cache invalidation. Existing scene import still embeds decoded textures and does not automatically create or select these archives. The byte budget covers resident mip pixels, not file buffers, source storage or temporary allocations.

Run `cargo run --release -p gana_assets --example mip_archive_bench` for a synthetic memory-backed checksum and generation comparison. Disk latency is excluded.

The optional mip cache builds content-addressed files by source pixels, dimensions, usage and cache version. Cache hits verify every level before returning a file-backed source. Corrupt entries are rebuilt. The surface and OpenGL streaming APIs accept a source resolver for newly registered textures and validate source identity and dimensions before changing residency. Existing embedded scene textures are still retained by the scene. Automatic scene packaging of external textures remains open.

Failed mip reads are quarantined per level until explicitly retried or replaced. Source read attempts are count-bounded even when they fail. The native OpenGL smoke test compares projected rendering from archive-backed sources against full textures.

## Background texture reads

`AsyncTextureMipSource` schedules fine mip reads or generation off the calling thread. Supply a shared `TextureMipWorkers` pool to avoid a thread per texture. The pool bounds queued jobs and worker count, and each source bounds outstanding levels and reserved pixel bytes. A request exceeding its per-source byte budget reports an error. Completed unclaimed levels can be discarded to make room for new demand.

The root fallback is still read synchronously during registration. Provider temporary allocations and operating-system file buffers are outside the prefetch budget. Pool destruction waits for queued work, so release the last pool reference away from latency-sensitive shutdown paths. The default source interface remains synchronous.

Run `cargo run --release -p gana_runtime --example texture_prefetch_bench` to compare synthetic generation and scheduling times. The wall-time result includes polling delays.

## Screen-error terrain streaming

Terrain chunk and render caches can select LOD using sampled height error, viewport height and vertical field of view. Errors and height ranges are cached per resident chunk and invalidated by dirty sample bounds. The selector uses distance to the local chunk bounds and a 10% dead band. Skirts account for measured edge deviations across LODs to cover steep mixed-resolution seams.

Budgeted updates load new chunks nearest first. A zero budget keeps existing chunks updated while loading none. Dirty chunks and LOD changes can still rebuild immediately. Spatial queries visit only tiles intersecting the view radius and its retention band.

SceneTerrain prepares transformed terrain objects with a shared new-chunk budget. World preparation combines frustum-culled static meshes and terrain batches. GlSceneRenderer::render_world submits both through the same material program and GPU caches. The caller supplies a matching camera and projection. Nonuniform transforms use a conservative scale bound for error selection. Terrain field replacement currently rebuilds that object's cache.

Run `cargo run --release -p gana_core --example terrain_stream_bench` for a synthetic CPU benchmark. Results do not measure GPU rendering or disk streaming.

SceneTerrain::invalidate can merge edited sample bounds before the next preparation. The caller must include every changed height sample and flag surface changes for full material refresh. Existing affected chunks rebuild even with a zero new-chunk budget. Unannounced storage changes rebuild the object cache for safety.

## Box sweeps against triangle surfaces

The runtime sweeps world-axis-aligned boxes against terrain and registered static mesh triangles using separating axes. Terrain queries clip candidate cells to swept rows and mesh queries traverse a shared bounds hierarchy. A parallel grazing test avoids false edge contacts when a box slides across a flat surface. The play session combines box, mesh and terrain hits, and translating dynamic boxes use the nearest hit during each movement step.

These queries use two-sided surfaces. Initial overlap is reported only for motion into the shallowest contact axis. The solver does not yet support rotating rigid bodies or general convex shapes. Dynamic pairs use discrete contacts by default, with an optional continuous mode. Terrain and mesh collision data are cached at registration time.

A local Windows release benchmark on a flat 257 by 257 heightfield measured about 0.001 ms per vertical box sweep over 1,000 queries and 0.093 ms per long diagonal sweep over 20 queries. These synthetic measurements cover the query only and do not establish a frame-time budget. Run `cargo test -p gana_runtime --release --lib terrain_box_cast_benchmark -- --ignored --nocapture` to repeat the measurement.

## Character movement on registered meshes

Play-session characters use box sweeps against registered static meshes alongside box colliders and dynamic bodies. A grounded character can step onto a walkable landing within its step height when the upward and raised horizontal routes have clearance. The landing sweep checks the slope limit and rejects steps beneath a low ceiling. Terrain grounding still uses its separate height and normal queries.

Animated characters can advance root motion through a play session with cached terrain, registered meshes and box collisions. The animation and character state roll back together when a step fails. This path uses the session's current dynamic collision snapshot.

## Static penetration recovery

Box overlap queries return a separating normal and depth for transformed box colliders and two-sided mesh or terrain triangles. The play session combines these queries. The box solver performs at most four corrections before and after integration, with each correction capped at one world unit. Pair and joint positional corrections also sweep against static geometry so they cannot directly move a box through a floor. Conflicting geometry can remain unresolved within the correction budget.

A local Windows release benchmark with 1,024 separated boxes resting on a flat 65 by 65 terrain field measured approximately 1.73 ms per simulation step over 50 steps. A separate no-terrain, separated-box benchmark measured approximately 76 us per step. Both are synthetic CPU measurements.

Characters also perform bounded overlap recovery against scene collision sources before movement. Each of four corrections is capped at half a world unit. Terrain recovery accepts upward-facing contacts. Conflicting geometry may require a different spawn position.

## Play-session trigger transitions

The play session tracks the character and dynamic boxes inside authored trigger volumes after each fixed step. Character events use PLAYER_TRIGGER_ID (zero), which is reserved outside scene object IDs. Spawn overlaps emit an enter event. Paused single stepping uses the same transition tracking. The session also sweeps collision-resolved movement segments for characters and dynamic boxes, merging adjacent intervals to preserve crossings within a tick. Spawn recovery is treated as a placement correction, not a swept path. Trigger events are grouped by trigger and object, with transitions in path order for each pair. Remote multiplayer trigger handling remains separate.

A local Windows release benchmark of 1,024 synthetic trigger volumes measured approximately 0.037 ms per long diagonal box sweep over 1,000 queries. Short sweeps rounded below 0.001 ms. Run `cargo test -p gana_runtime --release --lib trigger_sweep_benchmark -- --ignored --nocapture` to repeat it.

## Continuous translating box contacts

The box solver optionally enables continuous dynamic-pair impacts with
`BoxDynamics::set_continuous_pairs` or `PlaySession::set_continuous_box_pairs`.
The default remains discrete. Relative slab sweeps find the first impact;
a swept X-axis broad phase limits pair tests. Bodies share an event clock so
static impacts and earlier pair impulses change later predictions. Initial
overlaps are recovered with the bounded overlap solver before motion.
Contact impulses use the existing restitution and friction model.

The event loop has a bounded impact budget and leaves the step uncommitted
if it is exhausted. Boxes remain world-axis-aligned and translating. Joints
and final overlap corrections run after the sweep and are not a continuous
constraint solver. Deep or conflicting overlaps can remain unresolved.
Scene format 49 stores the optional scene-wide setting. Older scenes default
to discrete contacts. World bundles retain the setting in global scene data,
and play sessions apply it on startup. A caller can override it for a session.
The editor does not yet expose a control for this setting. Trigger tracing
follows the resolved motion when enabled.

A synthetic Windows release benchmark measured 73.7 us per discrete step
and 71.1 us per continuous step for 1,024 separated stationary boxes.
For 64 boxes arranged in 32 colliding pairs, it measured 16.4 us and 65.0 us
respectively. Each mean covers 50 steps, excluding state cloning and static
geometry. These results do not establish a production physics budget. Run
`cargo test -p gana_runtime --release --lib continuous_box_pairs_benchmark -- --ignored --nocapture`.

`BoxDynamics::set_velocity` and `apply_impulse` validate the resulting body
before updating it. Impulses are world-space linear impulses divided by mass.
The play session exposes corresponding methods that affect simulation state
without changing the authoring scene. Angular impulses remain unsupported.

Scene saves can embed mesh records and decoded textures in a text document.
The former 32 MiB aggregate limit has been removed. Mesh size diagnostics reuse the save encoder to measure
each record. Explicit removal checks object, terrain, vegetation and LOD references
and removes the associated scene-local source registration. Callers must protect
references held by external documents such as HLOD. Instance deletion leaves
assets available for placement. Automatic cleanup and external asset storage
remain open.

The runtime also provides experimental oriented rigid boxes. They store world
angular momentum and use midpoint angular velocity for free rotation. Uniform
box inertia supports offset impulses, single-point contacts and Coulomb friction.
Queries include oriented bounds, raycasts, box separating axes and sphere
contacts. A clipped intersection produces a bounded four-point contact patch.
An experimental discrete world steps fixed and dynamic boxes with bounded
substeps, a sweep-and-prune broad phase and iterative contact impulses. It
uses positional correction with slop and leaves the original world unchanged
on failure. The scene and play-session solver still use translating boxes.
Rotational continuous collision detection, general convex shapes and scene
integration remain open. The discrete world can tunnel at high speed.

One Windows release run of `rigid_world_benchmark` measured 12.29 ms for
1,000 steps of 128 separated boxes and 27.20 ms for 200 steps of 64 boxes
in 32 touching pairs. Both use zero gravity and 1/120-second steps. These
synthetic CPU measurements exclude scene integration and do not establish a
production physics budget. Run
`cargo test -p gana_runtime --release --lib rigid_world_benchmark -- --ignored --nocapture`.

`SceneRigidBoxes` provides an opt-in snapshot of scene box colliders for
experimental simulation. It resolves static hierarchy transforms and exposes
dynamic preview poses with their authored scale. It rejects triggers, buoyancy
and sheared box transforms. Mesh and terrain collisions are excluded. The
default play session remains on the translational solver. The rigid world
also exposes ordered ray and sphere queries with optional body exclusion.
The adapter can advance against a fixed clock and interpolate positions and
quaternions for preview. Failed frames preserve both the clock and the world.

The rigid-box primitives also offer linear box and sphere sweeps. Box sweeps
test separating axes over time. Sphere sweeps solve the distance to the
oriented box across slab intervals, including rounded edges and corners.
World queries return the earliest hit with stable ID ordering. Both sweeps
freeze orientation and exclude initial penetration. They are query APIs and
are not used by the discrete world step for continuous collision response.

A separate kinematic sweep uses conservative advancement with constant world
angular velocity. It returns a tolerance-based contact estimate and reports
iteration or precision exhaustion. This approximation does not follow the
torque-free angular velocity of an asymmetric body. The world query selects
the earliest result in stable ID order. One Windows release run measured
25.18 ms for 10,000 rotating-rod queries. This synthetic CPU measurement
excludes collision response and scene integration. Run
`cargo test -p gana_runtime --release --lib kinematic_sweep_benchmark -- --ignored --nocapture`.

Free-motion box sweeps approximate torque-free motion with bounded midpoint
segments. Each segment sweeps the constant midpoint angular velocity used by
the box integrator. The segment count depends on duration and the maximum
angular speed bound from principal inertia. The query reports budget exhaustion
and returns a tolerance-based estimate along this numerical path. It is not
exact rotational CCD and does not apply collision response. World queries
choose the earliest hit with stable body ID ties.

Rotating-box queries first reject pairs whose swept center paths cannot
approach within their enclosing sphere radii. The calculation includes a
floating-point margin. A seeded test compares rejected pairs against the
unfiltered separating-axis sweep. One Windows release run measured 142 Âµs
for 10,000 separated queries versus 2.24 ms for the unfiltered sweep. This
synthetic case excludes world traversal and does not establish a full-scene
budget. Run
`cargo test -p gana_runtime --release --lib swept_sphere_rejection_benchmark -- --ignored --nocapture`.

The runtime acceptance fixture serializes and reloads an authored scene, then
compares physics poses, trigger transitions, graph signals and rendered audio
across different frame schedules. A sustained run repeats 1,800 fixed ticks
and checks stable contacts and repeatable output. This fixture uses the default
translational solver and software audio rendering. It does not validate GPU
output, operating-system audio devices or a complete exported game.

The Windows player-package smoke test exports an authored scene with a falling
box and visual graph. It reloads the exported scene and checks simulation
results before launching the copied player against that scene. The graphics
smoke check verifies context initialization and a rendered frame. Clean-machine
validation and full visual parity remain open.

Headless reports include a versioned non-cryptographic fingerprint of ordered
graph, trigger, cinematic and audio-interaction events and final object poses.
Objects are hashed in ID order. Exact float bits make this useful for repeated
runs on the same build and platform. The fingerprint excludes UI events,
rendered pixels and audio samples, and is not a security check.

The `gana_headless` command accepts `--verify-repeat` to run the scene twice
and fail if reports differ. The tick limit applies to each run.

Separated oriented boxes can return closest surface witnesses by testing
vertex-to-box and edge-to-edge features. Overlapping or touching boxes use the
contact manifold query instead. These witnesses are intended for collision
queries and do not change the discrete solver.

Free-motion sweep contacts can include a representative world-space point.
Face contacts use a clipped patch centroid when available, with closest
witnesses as a fallback. These estimates do not apply impulses.

World contact queries select the earliest hit and return its representative
point. A test harness uses this point to resolve a fast box against a thin wall.
The world step remains discrete and does not automatically use this response.

Scene size inspection reports the encoded terrain records separately from
their generated mesh records. The core measurement API also works on scenes
that exceed the save cap. The read-only `gana_scene_inspect` command accepts a
saved scene and reports its current-format re-encoding sizes. Older input files
may differ in size from that encoding.
The inspector reports the signed change in bytes on resave and remaining
headroom. If current encoding exceeds the cap, it reports the error and still
lists the individual records.
Terrain records report height, paint and layer/tiling bytes measured during the
same encoding pass. The generated mesh remains a separate record.
Run `cargo run -p gana_runtime --bin gana_scene_inspect -- PATH` on a saved
scene. The command does not modify the scene.
It also accepts bundle directories and can emit versioned JSON or enforce a
current inline encoding budget with `--max-inline-bytes`.
It also lists meshes without scene-local references. A source registration
does not count as a placement. External documents such as HLOD can still
reference those meshes, so the list is not a deletion recommendation.

Source reimport updates vegetation mesh bindings alongside object references.
It rejects replacement of a generated terrain mesh and validates the scene
before committing the change.

The scene inspector sorts meshes by encoded size. Use `--top N` to limit the
listing or `--unreferenced-only` to show scene-unreferenced meshes. Totals still
cover the full scene.

Mesh size reports include the exact texture-record bytes within each mesh.
Terrain layer textures remain part of the terrain record total.

Texture fitting uses the same area filtering as mip generation, with
linear-light color, linear data or normalized normal-map handling. An opt-in
terrain import API fits images to the existing layer limit. Strict import
continues to reject oversized layers.

Scene reimport planning resolves existing project ancestors for missing models.
Deleted sources can therefore be reported while their embedded scene meshes stay
intact. The import worker still requires a canonical path inside the project.
The editor reports repeated debounced changes even when a file is already pending
review.
Scene reimport streams batches of up to 32 decoded sources through a bounded
channel. A request can contain up to 1024 sources. Each applied batch has its own
undo checkpoint. Cancellation retains batches already applied and discards the
remaining work. Source-link conflicts are checked when each batch is applied.
The reimport worker converts immutable source and dependency snapshots and checks
their fingerprint against the files after conversion. A detected change skips
that result for a later retry. Dependencies must be readable for this check.

Automatic scene reimport is opt-in for the editor session. The indexed watcher
queues new changes separately from review notices. Reimport waits until play and
other reimports stop, and later changes remain queued for another pass. Existing
source conflict checks and per-batch undo still apply. Automatic runs mark HLOD
proxies stale without opening a rebuild prompt.

Linked prefab sync can insert new template children in parent-first order,
including their box colliders and particle emitters. Template reparenting keeps
scene IDs and rejects conflicting local transform overrides unless reverted.
Removed members are deleted only when local overrides and external references
permit it. Explicit revert may discard local property overrides. Scenes with
opaque graph, UI or cinematic documents require manual resolution. Nested linked
prefabs remain unsupported.
Prefab capture, placement, sync and apply also preserve audio emitters and
reverb zones. Clips are shared by ID and conflicting clip content is rejected
before modifying the scene. Scene format 50 stores audio component baselines.
Version 49 links migrate with no audio component overrides.
Scene format 51 also tracks mesh ray collider membership per prefab member.
Capture and placement remap collider IDs, and sync preserves local overrides.
Version 50 links migrate with mesh ray colliders disabled in their baseline.
The prefab API offers a dry-run sync preview that reports added, removed and
reparented template IDs and preserved overrides. It validates against a scene copy.
The streaming planner and streamed world accept local observers paired with a
single `WorldOrigin` frame. They convert to global XZ before budget selection
and cell planning. Rebasing does not change global cell IDs or pending tickets.
This adapter does not rebase scene, physics or rendering state.
The collision-cache rebase API shifts box, mesh and terrain query transforms
together with an exact origin frame. It preserves trigger history, shares mesh
trees and retains terrain heightfields. The caller must shift other session
state separately before using the new frame.
The physics-state rebase helper additionally shifts dynamic box centers and the
character feet position. Velocities, grounded state, joints and buoyancy settings
are preserved. It validates before publishing changes. Session interpolation
history, authored scene transforms, audio and rendering remain caller-owned.
An opt-in play-session rebase also shifts root transforms, player and camera
positions, local lights, collision caches and interpolation history together.
Child transforms remain local to their parents. The basic session operation
rejects particles and audio without coordinated external state.
The editor scene is unchanged.
Water queries use surface-local wave coordinates. Rebasing rebuilds static water
indices and preserves live transform queries for moving water bodies.
Standalone particle and audio systems now expose origin shifts for live particles,
emitter histories, spatial voices, listener samples and reverb zones. They retain
motion, playback cursors and effect clocks. Their caller must shift the scene and
future listener samples into the same frame. The basic play-session operation
rejects these systems because it does not receive their external instances.
The explicit `rebase_origin_with_effects` operation accepts scene particle and
audio instances and listener motion history. It validates their shifts before
changing the session. The caller must supply matching instances, hold any audio
device lock and use the new frame for subsequent external samples. Cinematic
camera keys shift with the scene and active timeline, retaining playback time and
queued markers. Screen-space UI and the current scalar visual graph retain their
input and execution state. Behavior scheduling shifts its local XZ positions and
invalidates cached scene transforms while retaining tiers and running actions.
Graph numeric values are unchanged and have no declared spatial units.
Vegetation keeps its deterministic sites and density in the global grid. Terrain
sampling and render transforms use the current local frame, including after
resident chunks are regenerated. Vegetation observers are local XZ and density
callbacks receive global XZ. Device uploads track the changed local transforms.
The caller supplies the current frame and a world-space observer. Rejection
identifies the unsupported system, and rebasing is never automatic.
WorldOrigin also offers an exact local-shift check and accepts local observers.
The rigid preview uses the same check before changing its bodies and history.
Local cell bounds round outward when converting to f32, preserving conservative
coverage for culling. They include catalog overhangs and follow the supplied
origin frame.
The experimental rigid-box query API sweeps a translating capsule against
translating oriented boxes with fixed orientation. It uses segment-to-box
distance and a bounded numerical search for first entry. Initial penetration
and departing contacts are excluded. World queries support membership masks
and body exclusion. The default play solver does not use capsule sweeps.
World sphere and capsule sweeps can also return all hits, ordered by time and
then body ID. Optional membership masks and body exclusion apply before sorting.
Capsule overlap queries return a box surface point, outward normal and
penetration. Intersecting axes use separating planes of the box and segment
sum. World overlap results follow body ID order and support the same filters.
The release-mode capsule benchmark runs 10,000 identical queries against one
box. On the local Windows run, rejection took 0.42 ms and contact took 44.5 ms.
These synthetic timings are observations, not hardware budgets.
The asset library also provides a lossless RGBA PNG encoder using the vendored
zlib implementation. It preserves alpha and writes checked PNG chunks.

Scene format 52 stores generated terrain meshes as references to their heightfields.
Loading rebuilds the mesh and checks its content ID. The terrain record still contains
heights, paint and source layer textures. Other meshes remain embedded. Older scene
formats, including 51, remain readable. The former aggregate scene limit has been removed.
Round-trip tests cover compact references and legacy full mesh records.

Scene format 53 optionally run-encodes repeated terrain height bits and paint
weights. The encoder uses raw hex when runs would be larger. Decoding checks
run lengths, total sample count and paint weights before constructing a field.
Older raw records remain readable. Scene scale is subject to available memory.

Prefab capture now includes the heightfield behind each referenced terrain mesh.
Placement and linked sync share identical terrain data and reject conflicting
fields with the same mesh ID before changing the destination scene. This keeps
terrain editable after placement and after saving or applying prefab overrides.

Standalone `gana-terrain 1` documents store a heightfield and its mesh identity.
The reader limits input to 8 MiB and verifies the regenerated mesh. The scene
API can add a loaded terrain asset, sharing identical fields and rejecting
conflicts. Normal scene saves still embed terrain records. Direct streaming of
these documents remains future work.

Use `gana_terrain_extract SCENE MESH_ID OUTPUT` to extract a terrain from a
saved scene. The command creates a new document only and leaves the scene
unchanged. The scene inspector lists terrain mesh IDs.

Opt-in scene bundles use a version 54 manifest with external terrain documents.
Normal scene saves still use version 53. `save_bundle` creates a new directory
and writes the manifest after its terrain files. `load_bundle` derives filenames
from numeric IDs and document fingerprints, rejects non-regular files and checks
the fingerprints and regenerated mesh IDs. Fingerprints detect accidental changes
and do not provide cryptographic authentication.
The manifest has no fixed aggregate byte limit. External terrain documents
retain per-document validation. The headless runtime and editor accept bundles.

Use `cargo run -p gana_runtime --bin gana_scene_bundle -- pack SCENE NEW_DIRECTORY`
to create a bundle. Use `check DIRECTORY` to validate it or
`unpack DIRECTORY NEW_SCENE` to write an ordinary scene.
Pack and unpack require new outputs. Use `update SCENE_OR_BUNDLE EXISTING_DIRECTORY`
to replace a valid bundle manifest after its terrain documents are written.
Serialize updates to the same directory.

The ignored release stress test `terrain_bundle_exceeds_inline_scene_cap`
round-trips 17 terrain fields with four 256 by 256 layers each. The local run
produced 35,655,594 bundle bytes and exceeded the former 32 MiB scene cap.
This historical synthetic case does not measure production streaming.
Run `cargo test --release -p gana_core terrain_bundle_exceeds_inline_scene_cap -- --ignored --nocapture`
to repeat it.

Run `cargo run --release -p gana_core --example terrain_scene_save_bench` for
synthetic save and load timings. One Windows release run with a 257 by 257 field
and no scene objects produced 241 bytes for flat terrain, 70,129 bytes for stepped
terrain and 528,613 bytes for irregular terrain. Save times were 6.81, 6.95 and
8.74 ms respectively. Load times were 11.12, 10.92 and 11.77 ms. These single-run
observations include mesh validation or reconstruction and are not production budgets.

World export can opt into terrain bundles per cell. The world store detects
`cell_X_Z.bundle` directories alongside ordinary `cell_X_Z.gana` files and
rejects ambiguous cells. Background loading reports the manifest and referenced
terrain bytes actually read. Serialized budget preflight counts only documents
referenced by the current manifest. The cell save API updates bundled cells by
writing immutable terrain documents before replacing the manifest. Old documents
remain available to readers of the previous manifest. Writers must be serialized
by the caller. Unreferenced documents remain on disk until explicitly cleaned
up. Direct streaming of individual terrain documents remains open.

The read-only `gana_scene_bundle inventory DIRECTORY` command reports manifest,
referenced terrain and retained terrain sizes separately. It leaves unrelated
entries untouched. Inventory checks file metadata and references. Use `check`
to validate document contents and fingerprints before relying on a bundle.

The lit OpenGL vegetation path tests transformed mesh bounds against the local
camera frustum before batching and uploading instances. Streaming residency
still follows the supplied observers. Cull statistics report tested, culled and
visible placements and resulting batches. Other rendering paths can opt into
the same CPU frustum preparation API.
Vegetation LOD selection first rejects resident chunks beyond all observers.
`visible_with_stats` reports rejected chunks and remaining instance tests.

`BundleTerrainReader` snapshots the current terrain references and their serialized
sizes. It validates and decodes individual documents on demand, returning actual
read sizes for budget reconciliation. Readers keep using the captured revisions
after a bundle update. `WorldCellStore::terrain_reader` exposes this access for
bundled cells. The terrain extraction CLI accepts bundle directories. The normal
world loader still installs complete scenes, so incremental terrain residency
and scheduling remain open.

`BundleSceneLoad` stages verified terrain documents under per-step document and
byte limits. A failed step leaves its staging state unchanged. Once complete,
`finish` assembles and validates the captured manifest using the staged assets.
The steps perform synchronous IO and belong on a worker when used during play.
`gana_scene_bundle check-staged DIRECTORY MAX_DOCUMENTS MAX_BYTES` exercises
this path. A budget smaller than the next document reports the required size.
`WorldCellStore::bundle_load` exposes staging for bundled cells. The final scene
still owns all decoded terrain; this does not yet provide partial residency.

The world worker uses staged bundle loading and checks cancellation between
64 KiB manifest, terrain and inline scene reads. A read already in progress, document decoding and final
scene validation can still finish before cancellation takes effect. Cancelled
steps discard their newly staged documents. Inline scene file reads use the same
bounded cancellation checks before decoding.
When a cancelled request still occupies the worker slot, the world defers the
next load and retries on a later update. Deferred requests are reported in
`WorldUpdate` and cumulative streaming metrics. They are not load failures.

`refresh_unloaded_cell` invalidates cached size and failure information after an
external edit to a nonresident cell. The catalog must remain valid. Resident and
loading cells are rejected so the active scene is not silently replaced.

`plan_render_passes` retains opaque instancing and orders transparent instances by
transformed mesh-bound centers. Callers own blend and depth state for each pass.
Mixed-alpha meshes retain opaque ranges in the opaque pass and sort their
transparent ranges by instance. Intersecting transparent faces and texture-only
alpha need additional handling.
`GlSceneRenderer::render_ordered` submits both passes and requests state changes
through a caller callback. It requests restoration even when submission fails.
The planner indexes scene assets once per nonempty plan and validates instance
transforms and material overrides before submission. Invalid inputs are rejected
for both opaque and transparent batches.

Use `cargo run -p gana_runtime --bin gana_world_export -- SCENE_OR_BUNDLE NEW_DIRECTORY CELL_SIZE --terrain-bundles`
to export a world with bundled terrain cells. Omit the flag to use inline cells.
The exporter requires a new output directory.
Use `gana_world_export plan SCENE_OR_BUNDLE CELL_SIZE --terrain-bundles --json`
to partition and measure the proposed output without writing files. The plan
reports per-cell encoding errors and exact serialized bytes, excluding filesystem
overhead. Omit `--terrain-bundles` to evaluate inline storage.
Add `--max-cell-bytes N` to fail the plan when any cell exceeds the specified
serialized-byte budget. The report remains available on stdout.
The export command also accepts `--max-cell-bytes N` and checks the plan before
creating the output directory. This adds a serialization pass when enabled.

Run `gana_world_audit DIRECTORY --json --max-cell-bytes N` to decode exported
cells individually and check ownership, catalog coverage, duplicate object IDs
and serialized size. The budget is optional. Status 1 indicates cell errors
and status 2 indicates invalid arguments or a world-open failure. The audit
can compare shared meshes, sources, LOD chains, terrain and audio with
`--shared-resources`. This retains one copy of each unique resource for exact
comparisons and increases memory use. Runtime behavior requires separate tests.

## Headless world traversal

Run `cargo run -p gana_runtime --bin gana_world_traverse -- WORLD ROUTE.json`
to exercise the streaming worker at successive world-space XZ positions. Each
stop waits for pending work to settle and checks its required cells. The JSON
report includes resident and peak byte estimates, load counts and recent p95
load latency. Status 1 indicates a failed check and status 2 indicates invalid
input or a startup failure.

```json
{
  "load_distance": 20,
  "unload_distance": 30,
  "max_resident": 16,
  "max_in_flight": 2,
  "timeout_ms": 5000,
  "stops": [
    { "observer": [1, 1], "required_cells": [[0, 0]] },
    { "observer": [100, 1], "required_cells": [[10, 0]] }
  ]
}
```

Choose required cells for the actual world catalog. Optional fields include
`serialized_cell_bytes`, `estimated_cell_bytes`, `terrain_cache_bytes` and
`max_load_p95_ms`. The latency budget requires at least one completed load.
Set `check_snapshot` to true to also assemble and validate the resident scene
at each stop. This can temporarily increase memory use.
Each stop can include `required_objects` with scene-local IDs. Use decimal
strings for large IDs. Missing IDs fail the traversal check.
Set `motion_samples` to sample linear movement between stops while the worker
runs. `motion_interval_ms` defaults to 16 and accepts values from 1 to 100.
The route is limited to 10,000 movement samples and 60 seconds of scheduled
movement. Each stop settles after its movement segment.
Timing depends on the machine and filesystem. The timeout applies to settling
each stop. Shutdown may wait for an in-progress IO operation. The verifier
does not render or simulate gameplay.

`BundleTerrainResidency` selects immutable terrain documents in caller priority
order under a serialized-byte budget. Its synchronous steps bound document count
and bytes, expose the next required size, and install no newly read documents
after a failure or cancellation. Residents can be inspected in mesh-ID order.
Decoded heap use can exceed the serialized budget. The world loader still
installs complete scenes, and frame-thread callers must schedule blocking reads
on an IO worker.

Open a residency session through `WorldCellStore::terrain_residency` for a
bundled cell. Inline cells return no session. Refreshing with a new bundle
snapshot reuses unchanged selected revisions and queues replacements. Invalid
selections leave the previous session intact.
Residency status reports selected pending and resident document counts and
serialized bytes. Cancellation is checked during bounded file reads as well as
between documents. Document decoding remains non-interruptible.
The residency budget can be changed after a request. Selection is reconsidered
in the original priority order, evicting residents or queuing previously excluded
documents as needed. Pending IDs and serialized sizes are available in that order
for scheduling without file reads.

Before installing a streamed cell, the runtime checks shared mesh assets,
sources, LOD chains, terrain and audio clips against resident cells. Conflicting
identities fail the load and can be retried after repair. The comparison scans
resident resources without copying them. Global collision settings are also
rejected in cell payloads.
The worker also checks each loaded cell's ownership and horizontal bounds
against the catalog. Edits outside the recorded coverage require rebuilding the
world catalog before loading. Validation runs on the loader thread.

The shared multiplayer world exposes a server-side respawn operation that
clears motion and pending inputs while retaining input sequence history.
`MultiplayerServer::respawn_player` queues reliable notices after the next tick
for the owner and interested peers. A full reliable queue defers the notice
until a later tick. `MultiplayerClient::poll` exposes notices in `respawns` and
snaps admitted remote tracks. The application applies the owner's notice through
`PlayerPrediction::snap`. Late notices use the latest received authoritative
sample to avoid rewinding. Duplicate snaps are rejected. The server advances
an input generation on respawn. Owner notices update the client's generation,
and the server rejects commands from older generations. Reconnecting owners
receive a generation sync. Generation zero uses the original command format.
The generation fence does not provide authentication or encryption.

Static glTF conversion forces opaque material alpha to one and preserves the
base color alpha factor for blend materials. Masked materials are imported as
opaque with a compatibility notice. Texture-only alpha blending also produces
a notice. The glTF conversion cache version changes with these semantics.
`PlayerPrediction::snap` validates the snapshot and rejects duplicate snaps.
`RemoteRoster::snap` requires current membership and rejects pre-admission snaps.
Player admission and respawn validate positions against the snapshot wire limits
before changing world or peer state.

The glTF accessor reader applies sparse overrides to a strided base or an
initially zero-filled accessor. It validates index types, ordering, bounds,
offset alignment and buffer lengths. Sparse data is expanded into a bounded
packed buffer. Compressed buffer views remain unsupported.

The glTF importer converts triangle strips and fans into triangle lists.
Strip winding alternates, and repeated-index triangles are skipped for strips
and fans. Accessors without buffer views are initialized to zero within the
same allocation limit used for sparse expansion. OBJ texture coordinates may
contain one or two components. An omitted V component defaults to zero before
the importer's vertical coordinate conversion.
The importer reverses triangle winding when the composed node transform
reflects the mesh. Two inherited reflections cancel.
The static glTF compatibility inspector reports omitted vertex colors,
missing texture coordinates and unsupported texture coordinate sets or
transforms for all supported material texture channels.

OBJ and MTL readers share a bounded logical-line reader for backslash
continuations. Dependency inspection, cache snapshots and live conversion
use the same statements and retain physical source line numbers for errors.
MTL dissolve and transparency set opacity in source order, with values
restricted to the range from zero to one.
An OBJ material-library statement may list multiple whitespace-separated
MTL filenames. A single filename containing spaces remains supported.
Repeated libraries are loaded once, and every library participates in
dependency tracking and cache invalidation.

Play sessions expose all-hit ray, sphere and world-aligned box queries.
Each query returns the nearest contact per object across static boxes,
dynamic boxes, registered meshes and terrain. Results are ordered by distance
and then object ID. When an object has multiple collision representations,
only its nearest contact is returned. Box casts retain the existing
motion-into-contact rule for initial overlaps.

Scene overlap queries return the deepest penetration per object, ordered by
depth then ID. Sphere overlaps include contact position and separation normal.
Boxes are treated as solids, while mesh and terrain triangles are two-sided
surfaces. Exact tangency is excluded. Box overlaps exclude triggers and sphere
overlaps allow the caller to include them. The filtered box overlap API also
allows triggers to be included.

Navigation queries accept per-polygon exclusions and traversal cost multipliers
from 1 through 10000. Costs apply when entering a polygon. The lower bound keeps
the distance heuristic admissible. Dynamic obstacles and filter exclusions are
combined for each query. Agents, crowd members and behavior-host agents can
change filters independently and replan immediately. An excluded starting
surface must have an eligible surface within the agent's snap distance.

Navigation polygons can be assigned area IDs from 0 through 31. Area 0 is
the default. Query filters can exclude an area or apply a cost multiplier
that combines with the polygon multiplier. Area assignments survive origin
shifts and are stored in `gana-nav 2` files. Untagged meshes retain the
`gana-nav 1` format. Areas can also be assigned using a world-space box or
polygon slope. Box selection clips each polygon's triangle fan against the
six box planes and includes touching boundaries. Slope uses the maximum inclination of the polygon's triangle fan,
measured from horizontal. Unmatched polygons remain unchanged. These rules
require caller-selected areas and thresholds. Automatic semantic classification
remains open.

The headless tool inspects or writes a new navigation file without replacing
the input or an existing output.

```text
cargo run -p gana_runtime --bin gana_nav_areas -- inspect input.nav
cargo run -p gana_runtime --bin gana_nav_areas -- assign input.nav new.nav 2 7 3 1
cargo run -p gana_runtime --bin gana_nav_areas -- box input.nav boxed.nav 7 0 -1 0 10 2 10
cargo run -p gana_runtime --bin gana_nav_areas -- slope input.nav sloped.nav 3 30 60
cargo run -p gana_runtime --bin gana_nav_areas -- inspect-box input.nav 0 -1 0 10 2 10
cargo run -p gana_runtime --bin gana_nav_areas -- inspect-slope input.nav 30 60
```

The inspect commands report selected polygon IDs and their current areas without
writing a file. Assignment commands use the same selectors.

The runtime indexes nondefault areas for sparse exclusions. A synthetic debug
test with 10,000 polygons and 100 filters measured 11.0 ms for full scans and
2.85 ms for indexed filtering on one local run. This measures exclusion-set
construction only. Run `benchmark_sparse_area_exclusions` with
`--ignored --nocapture` in the runtime library tests to repeat it.

Navigation reachability queries return polygons ordered by accumulated traversal
cost, with a cost budget and a result limit. The result indicates truncation.
Costs use polygon-center edges and the same filters as pathfinding, so they
are estimates of corridor cost rather than exact surface travel distances.

Reachability results can be sampled by horizontal polygon area using three
caller-supplied random values. Samples follow the polygon triangle surface.
The cost budget applies to polygon centers, so it does not guarantee an exact
travel distance to each sampled point.

Verified terrain documents can be staged into a matching bundle snapshot without
rereading their files. Staging checks revision fingerprints and sizes, shares
immutable field storage and rejects mismatches atomically. Pending documents
can be prioritized explicitly.

StreamedWorld::with_terrain_cache enables a worker-owned, least-recently-used
cache across cell loads. The budget counts serialized terrain bytes retained by
the cache. It excludes installed scenes, transient decoding and GPU memory.
Documents larger than the cache budget still load through ordinary staging.
Cell installation remains atomic at scene granularity.

WorldStreamOptions combines serialized cell, estimated decoded cell and terrain
cache budgets with persistent changes. StreamedWorld::terrain_cache_stats
reports the worker cache counters. Replacing persistent changes recreates the
worker and resets these counters.

Scene decoding checks terrain geometry when constructing each terrain-mesh
record. It skips a second terrain reconstruction only when every terrain has
a unique, checked record. Other scene encodings retain full terrain validation.

The release example terrain_cache_bench compares ordinary and cached complete
cell loads. On one Windows machine, four synthetic 129 by 129 heightfields and
ten passes produced median totals of 143.274 ms ordinary and 101.214 ms cached
across three runs. Median cache fill was 17.320 ms, measured separately. The
OS file cache was warm, and the workload excludes rendering and GPU uploads.
These timings are diagnostic and need representative project measurements.

Navigation meshes can be copied into a shifted local frame while preserving
polygon IDs. Rebind obstacle exclusions, agents, crowds and behavior hosts to
the new mesh before switching frames. Rebinding validates geometry and obstacle
revisions. External obstacle bounds and future targets must use the new frame.
This is an explicit navigation operation and does not automatically rebase the
streamed world or all runtime systems.

Waypoint routes and route navigators can be rebound to a shifted navigation
frame. Wait timers, pause state and current goals are preserved.

Visual graph analysis follows event execution links and their data dependencies.
It reports potentially reachable nodes and numeric slots without running the
graph. Both branch paths are included, so reachability does not prove execution.

Scene behavior bundle validation checks graph references to scene objects, UI
nodes and buttons, localization catalogs and cinematic timelines. Live session
attachment also checks its current resources. Binding findings identify unused
condition names and slots without reachable graph writes. These are advisory
because an external host can initialize slots or use additional conditions.

Graph events use a shared resumable executor for normal play and debugging.
A debug session stages state and signals, supports bounded execution and stops
before breakpoints. Only a completed session returns a result. Live previews
never dispatch signals or modify the play session. The editor debugger UI
remains open.

A synthetic Windows release test ran 50,000 small tick events in 13.228 ms
through normal execution and 12.454 ms through explicit stepping in one run.
This single run is sensitive to noise and does not measure a prior version or
a production scene.

Graph debug probes evaluate pure data nodes and input ports against staged
state. They do not execute actions. Compiler errors identify affected nodes
and links. The graph inspection command can replay bounded ticks in isolation
and stop before a requested node. It does not simulate external gameplay hosts.

Binary PGM decoding now shares a bounded parser between single fields and
tiled imports. Tiles overlap by one sample and use centers relative to the
full map. Scene installation stages all objects before committing, sharing
identical terrain assets. PNG heightmap conversion preserves grayscale samples
through 16 bits and uses the existing bounded PNG decoder. The headless import
command writes a new bundle. Tile normal continuity and automatic world
partitioning remain open.

Tiled terrain export checks object transforms, grid alignment, coverage and
overlapping samples before writing a 16-bit PGM. Export quantizes heights over
the selected range and does not retain absolute X/Z position.

A Windows release test decoded and built tiles for a synthetic 1025x1025
8-bit PGM five times in 15.822 ms in one run. This excludes mesh generation,
scene installation and disk IO. Run the ignored benchmark
`benchmark_tiled_heightmap_decode` to measure it locally.

Aligned terrain objects can be inspected for mismatched shared height samples.
Stitching averages shared samples or takes the lowest object ID's value.
World-space multi-tile brushes use the same original samples for each stroke,
including neighboring tiles when smoothing. A stroke rejects existing height
seams until they are repaired. Changes stage new mesh assets before updating
the scene, leaving other instances unchanged. Old assets are retained by
default. Explicit cleanup can remove unreferenced replaced assets while
protecting IDs used by external documents.

This workflow requires unparented, unrotated, unit-scale objects at Y=0 with
matching spacing and aligned sample grids. Overlapping interiors are rejected.
Only selected tiles participate. Matching heights do not guarantee matching
normals or paint across borders. The editor does not yet expose these
multi-tile operations.

The multi-tile paint implementation compares normalized four-channel weights
on shared samples. Painting uses one world-space falloff across selected tiles.
Repair can average weights with deterministic integer rounding or use the
lowest object ID. Paint operations require matching layer maps and tiling,
and painting rejects existing weight seams until repaired. The same staged
asset installation and explicit cleanup rules apply as for sculpting. Rust
workspace tests and strict Clippy passed on Windows.

For aligned terrain objects with matching border heights,
`Scene::terrain_seam_normals` computes shared gradients from both sides of
the border. `SceneTerrain::set_seam_groups` opts the runtime renderer into
this behavior for explicit groups. Changed objects or invalidated heightfields
refresh the normals and rebuild render caches. These normals are transient
and do not change scene asset IDs. `Scene::terrain_seam_groups` discovers
connected edges and corners within a supplied selection, omitting isolated
tiles. `SceneTerrain::discover_seam_groups` validates matching heights before
enabling the groups. Discovery must be called again after changing the
selection or layout. Editor controls remain open.

The runtime caches selected object indices for seam signature checks. Each
check verifies IDs at their cached indices. Reordering or removal triggers a
fresh scene lookup, and missing objects produce an error. A synthetic debug
benchmark with 64 terrain IDs among 20,064 objects measured 20 repeated
linear lookups at 57.7 ms and 20 cached signature checks at 0.31 ms on one
local run. This measures lookup and signature work only. It excludes rendering
and normal regeneration. Run the ignored
`benchmark_seam_signature_with_many_unrelated_objects` runtime library test
with `--ignored --nocapture` to repeat the comparison.

### Terrain cache memory diagnostics and resizing

`WorldTerrainCache` budgets serialized document bytes. Its statistics also
estimate decoded height, paint and source-layer backing storage, counting shared
allocations once across cached cells. This estimate excludes generated meshes,
GPU resources, allocator overhead, temporary buffers and caller-owned scenes.
`set_budget` evicts least-recently-used cached cells immediately when shrinking.
`StreamedWorld::set_terrain_cache_budget` requests a change on the existing
worker. The worker applies it before its next cell load. The reported budget
reflects the last applied value. Loaded scenes remain owned by the world.

An optional decoded-field budget adds a second cache admission limit.
`WorldTerrainCache::set_field_budget` evicts least-recently-used cells when
needed. A cell whose fields alone exceed the limit still loads for the caller
and bypasses the cache. `StreamedWorld::set_terrain_field_budget` applies the
limit before the next worker load. `None` removes the field limit. The limit
covers retained field storage, excluding temporary decoding and loaded scenes.
Cache replacement keeps the previous verified snapshot until the new scene
finishes validation. Cancelled or failed loads preserve the previous entry and
its LRU position. Cloned terrain fields share their backing storage.

Prefab capture rejects overlapping nested links. Callers can explicitly capture
flattened values with `from_scene_flattened` when independent copies are intended.
Applying a linked instance rejects external children because the prefab format
cannot represent them as structural overrides. The read-only sync preview uses
the same validated sync path and reports changed or locally preserved properties
for existing members. Nested link persistence and structural overrides remain open.
Prefab operations index component hashes for batch comparisons. Source reimport
rejects a replacement that aliases a generated terrain mesh and validates
colliders before committing the updated scene.
The headless prefab inspector uses the same preview path for inline scenes and
bundles. Its JSON report represents template IDs as decimal strings. It leaves
both inputs unchanged and reports validation conflicts through its exit status.

Play sessions expose character-tracked origin rebasing as an explicit call after
simulation. The caller owns the origin and coordinates external effects and
rendering inputs. The ordered world renderer prepares terrain and static geometry
together, then submits opaque and depth-sorted transparent passes with state
restoration. Sorting uses bounds centers and cannot resolve intersecting faces.
`GlSceneState` captures depth and blend settings and restores them on drop.
The Windows runtime tone-map smoke test exercises the ordered terrain path,
checks a changed foreground pixel and verifies restoration of those settings.

The world terrain cache can reuse a verified document from another cached cell
when mesh ID, document fingerprint and serialized size all match the receiving
snapshot. This shares decoded field storage across cells. Serialized admission
still counts each cell's documents independently. Reuse counts are recorded
after a successful load. Cache eviction leaves caller-owned scenes intact.
An index maps each revision to its resident cells and is updated on replacement
and eviction. Cancellation is checked during revision lookup.

Graph debug sessions can return a structured trace for each successful step.
It records the node kind, evaluated inputs, next node, emitted signal and tick.
Failed steps invalidate the session. The headless graph inspector prints this
information and accepts `--max-steps N` from 1 through 1024 with `--trace-tick`.
Stopping at a breakpoint or step limit discards the staged event state.
`--trace-event` can inspect `start`, `interact`, `object:ID`, `ui:ID` or
`marker:ID`. Non-start events begin after the start event in a fresh state.
Event tracing and tick tracing are mutually exclusive.
The inspector accepts repeated `--watch NODE` options for data nodes. Values
are evaluated against the staged state before each step. Probe errors are
reported individually and do not execute actions or interrupt the trace.
Successful traced actions report changed number slots, visibility overrides,
locale requests and cinematic requests. Unchanged values produce no change record.

An ignored synthetic Windows debug test loaded 12 cells sharing one 33 by 33
field in 59.7 ms with independent caches and 39.0 ms with a shared cache on one
local run. The shared run read one terrain document instead of 12. Timings
include scene loading and validation. Run `benchmark_shared_terrain_revisions`
with `--ignored --nocapture` in the runtime library tests to repeat it.

Ordered OpenGL scene rendering supports full textures, streamed mips and
projection-coordinated mip storage. The projection accounts for a mixed
material instance once across the opaque and transparent passes. The mip
preparation path also deduplicates repeated mesh and material overrides.
Pass state restoration is attempted after errors, and both errors are
reported if drawing and restoration fail.

The ordered world renderer can prepare terrain and static geometry, project
texture detail, request bounded mip uploads and draw both passes in one call.
Its persistent stream and projection are caller-owned. Newly visible textures
need enough upload budget for a fallback mip. An optional source resolver supplies file-backed or shared mip providers.
Provider errors are propagated before drawing. Earlier successful registrations
remain queued for a subsequent retry.

The world path validates that every projected surface has an uploaded
fallback before starting either render pass. Insufficient upload limits return
an error and preserve queued uploads for retry. Validation performs no GL calls.

Texture mip demand reports exact requested levels as CPU-resident, waiting or
failed. Coarser fallbacks do not count as exact residency. The GL coordinator
exposes the same counters separately from its pending GPU uploads.

Exclusive visible-world retention drains queued GPU uploads within the frame
budget before releasing textures outside the current plan. Shared streams keep
their resources by default. Pending-only flushing does not generate finer
mips. Retention is opt-in because other consumers may still need those keys.

World mip upload statistics include the number of released texture sources.
Surface rendering preserves both draw and texture cleanup errors when both fail.

Meshes cache sorted unique explicit material slots when assignments change.
Render ordering and mip preparation reuse those slots without scanning every
triangle each frame. The cache is copied for deformed meshes and included in
heap estimates.

The OpenGL scene renderer can optionally retain only meshes in the current
draw plan. Ordered rendering retains the union of both passes before drawing,
so transparent meshes survive between passes. The default retains scene assets.
Visible retention can cause reuploads at visibility boundaries.

Ordered rendering uploads the union of mesh buffers before entering either
render pass. Successful uploads remain cached if a later upload fails. Frame
statistics attribute each new upload to its first pass. The caller can retry
after resolving a budget or device error.

Retained mesh synchronization validates all requested IDs and source
collisions before evicting cached buffers. Requested IDs are always included
in the retained set. Device upload failures can still leave successful
uploads cached for retry.

The renderer can change its mesh payload budget when current residency fits.
Callers may explicitly retain a live mesh set before reducing the budget.
Budget changes never evict buffers implicitly.

The shared OpenGL material program can opt into an clustered light
snapshot. The CPU builds a bounded world-space grid and packs separate point
and spot records into four RGBA texels each. Spot cells use a conservative
cone test. OpenGL uploads offsets, indices and records as texture buffers,
subject to device limits and an optional payload budget. Points outside
the grid use the frame's bounded local-light fallback. Replace the snapshot
when lights move or change order. Editor preview integration, automatic
grid placement and local shadows remain open.

Clustered snapshots can update existing texture buffers when payload sizes
match. Size changes require a new snapshot. A device error during an update
prevents binding until a successful retry. Updates can synchronize with GPU
work using those buffers.

The camera-centered grid helper snaps its origin to cell boundaries so small
camera movements keep the same layout. It rejects invalid sizes and coordinates
that cannot represent adjacent cells. Callers choose the grid dimensions and
when to rebuild the light lists.

The material program can opt into camera-grid preparation. It retains the CPU
grid and light inputs to reuse unchanged frames. Color, intensity and inner
cone changes update only GPU light records when membership is unchanged.
Position, radius, outer cone, direction and zero-intensity changes rebuild
membership. Failed preparation discards the GPU snapshot and cached inputs.
The configured budget covers GPU payloads per snapshot. The retained CPU grid
and temporary replacement allocations require additional memory.

Budgeted grid construction checks fixed payload sizes before allocating cells
and limits light references while building. The budget describes GPU payload
bytes, excluding CPU grid storage and driver overhead.

Camera-grid statistics report occupied cells, total light references and peak
lights per cell. The cached statistics are reused with the grid.
A synthetic Windows release test with 256 points, 64 spots and 1,024 cells
measured 423.8 microseconds for grid build and disposal and 1.9 microseconds
for record validation and refresh on one run. It excludes GPU work.
Repeat with cargo test --release -p gana_runtime --lib benchmark_cluster_rebuild_and_shading_refresh -- --ignored --nocapture.

The experimental rigid-box world can opt into static heightfield contacts.
The terrain query transforms triangles into box space and reduces aligned
contacts to four surface points per terrain object. The solver applies
restitution, friction and positional correction using the terrain material
and default collision group. Scene previews can advance a fixed clock with
this path while preserving pose history on failure.
Contacts are discrete and two-sided. Fast bodies can tunnel. A query rejects
more than 4096 intersecting triangles per body. General shapes and mesh
contact solving remain open.

An optional translational terrain sweep tests a rigid box at its current
orientation before advancing it. The solver resolves the first surface hit
and can repeat up to four times per substep. Bodies with angular momentum
use discrete movement, including after an impact introduces rotation.
This does not provide rotational CCD or continuous box-to-box contacts.
The rigid scene adapter and headless runner reject scenes that enable
continuous box-to-box collisions. The regular play-session box solver
supports that setting independently.

The rigid-box solver reuses initial terrain contacts when impulses leave
the pose unchanged. It refreshes queries for bodies moved by box-pair
position correction. A synthetic release benchmark measures oriented
terrain contact queries with 256 boxes on a flat heightfield.
On one Windows release run, 256 queries on a flat 129 by 129 heightfield
took a median 1.279 ms over 15 iterations. This measures CPU queries only.
Repeat with cargo test --release -p gana_runtime --lib benchmark_rigid_terrain_contacts -- --ignored --nocapture.

Rigid step statistics count terrain contact queries and refreshes,
rotation fallbacks and exhausted sweep budgets. An exhausted budget
leaves the body at its last contact with remaining motion unadvanced.

Scene rigid previews can return combined solver statistics across all fixed
steps in a frame. Zero-step frames report no work. Statistics and poses
are published only after the entire frame succeeds.

Heightfields and static meshes share oriented rigid-box surface queries.
Mesh queries traverse the existing local triangle trees and evaluate
contacts in world space, preserving nonuniform instance scale.

The experimental rigid world can combine static mesh and terrain snapshots.
The solver chooses the earliest sweep hit across both sources and records
separate work counters. Scene previews support the same fixed-frame path.
Surface instances should have distinct object IDs. Rotating bodies still
use discrete contacts and general convex shapes remain unsupported.

Rigid contact tracking can sample static surfaces with body pairs. Failed
surface queries preserve the previous sample. Events describe overlap at
sample times and can miss transient sweep hits.

At multi-surface corners, position correction processes planes in depth
order and accounts for displacement already applied during the pass.
The plane approximation is refreshed on the next substep.

A synthetic Windows release run measured 256 static mesh contact queries
at 1.174 ms and 256 downward sweeps at 0.588 ms, median over 15 runs.
The mesh is a flat 129 by 129 heightfield converted to triangles. These
CPU timings exclude tree construction and simulation. Repeat with
cargo test --release -p gana_runtime --lib benchmark_rigid_static_mesh_queries -- --ignored --nocapture.

Rigid previews expose interpolated poses in object-ID order. A render
snapshot can apply them in place after validating the dynamic layout.
Updates are atomic and leave the authoring scene unchanged. Simulated
rotations may exceed authored collider limits, so snapshots are render-only.
A synthetic Windows release run with 10,000 objects and 128 moving dynamic
poses measured median 344.5 microseconds for unbound reuse, 34.1 for bound
updates and 927.3 for cloning over 15 iterations. Rendering is excluded.
Repeat with cargo test --release -p gana_runtime --lib benchmark_rigid_preview_scene_updates -- --ignored --nocapture.

The frame-to-scene helper stages the clock and rigid preview, then applies
interpolated poses to a reusable render snapshot. A failed step or invalid
layout leaves all three unchanged. Static surface sweeps are optional.

Reusable rigid pose bindings cache dynamic object indices. Each update
checks the object and collider layout and returns changed IDs for renderer
invalidation. Rebind after changing the layout.

Bound frame advancement stages physics and clock updates before applying
render poses. Stale bindings preserve the previous frame and simulation.

The opt-in rigid headless runner advances a scene through fixed ticks and
bound render-pose updates. Reports include solver counters and a same-build
fingerprint of world state and changed IDs. The authoring scene is preserved.
The CLI accepts a scene file or bundle, an optional tick count and
--mesh-surfaces, --sweeps, --verify-repeat and --json. Mesh surfaces use
authored static mesh ray colliders only when explicitly enabled. Heightfields
are included. Triggers and buoyancy are unsupported by the rigid adapter.
Run cargo run -p gana_runtime --bin gana_rigid_headless -- SCENE 120 --sweeps --verify-repeat --json.
The rigid CLI accepts --expect-fingerprint HEX16 to fail on a changed
same-build result. Fingerprints are diagnostic and can change across builds
or platforms. Repeat verification runs the simulation twice.

The standard gameplay headless CLI also accepts --json and --expect-fingerprint HEX16.
A mismatch exits with an error before reporting success. JSON includes event counts,
final character position and verification flags for automation.
Rigid replay fingerprints include the initial body state, tick count and
selected options, including for zero-tick runs. They do not identify all
authoring data or static surface geometry.

The rigid headless CLI can sample post-step contact transitions with
--contact-events. Reports count begins and ends and fingerprint their ordered
identities. Sampling adds collision queries and can miss transient sweep hits.

PlaySession offers optional third-person follow-distance smoothing after
obstruction queries. Retraction is immediate and return uses an exponential
response in elapsed seconds. Camera cuts reset the history. This does not smooth
rotation or replace collision queries.

Rigid world debug snapshots expose bounded contact patches, source types and
kinetic energy without stepping the world. The returned patch count is limited,
while total contacts and query cost depend on scene size. The rigid headless
CLI accepts --debug-contacts LIMIT to include a final snapshot in JSON.

Play sessions support runtime-only distance joints between dynamic boxes.
Diagnostics report current distance, signed error and axial relative speed.
The speed is undefined for coincident centers. These joints are not serialized.

The translational box solver defaults to four correction passes per step.
BoxDynamics and play sessions can set one to 32 passes. Additional passes
can reduce distance-chain error while increasing collision query cost.
The ignored benchmark_distance_chain_solver_passes test measures synthetic cost.

World traversal routes accept optional positive max_peak_serialized_bytes and
max_peak_estimated_bytes limits. The verifier compares sampled peaks during
movement and settling against each limit. Equality passes. The CLI reports
per-stop violations and exits with status 1 when a limit is exceeded. These
figures describe tracked resident data and estimates, not process memory.

A local Windows release benchmark stepped a synthetic chain of 64 boxes and
63 distance joints for 100 ticks with zero gravity. One, four and 16 passes
took 0.726 ms, 2.126 ms and 7.771 ms respectively on one run. The final summed
absolute joint errors were 4.1405, 1.9795 and 0.1100 world units. This measures
this synthetic chain only. Run benchmark_distance_chain_solver_passes with
--release --ignored --nocapture to repeat it.

The asset audit accepts --characters to validate each skinned glTF or GLB node
using the character importer. It reports joint, clip and morph counts or a
node-specific error. It loads document buffers once per source and writes no
cache. Up to 128 skinned nodes per source are supported by the audit. Static
import notices still appear for static sources. When the static importer
rejects a skinned or morph scene, the audit checks static nodes in the default
scene individually. Mixed scene reports include node errors and geometry bounds.
Character bounds are in mesh space and static bounds include scene transforms.
The static audit limits total vertices to the importer vertex limit.

Runtime box distance limits permit free motion between minimum and maximum
center distances. The solver corrects violations and removes outward axial
speed at the active boundary. Fixed and limited constraints cannot share a
body pair. Limits are runtime-only and are removed with either body.
The PlaySession API exposes creation, removal and read-only diagnostics.

World traversal routes accept an optional max_stop_elapsed_ms wall-time limit.
The measured interval includes movement, settling and optional snapshot checks.
Reports list violating stops and fail the command when the limit is exceeded.
Machine load affects this measurement, so compare runs on the same hardware.

Traversal reports retain the slowest completed cell load and sample count per
stop, including loads observed during movement. The optional max_cell_load_ms
limit fails the route when a completed load exceeds it. Stops without loads
have no peak and do not violate the limit. The rolling global latency window
can still be used for percentile budgets.

Traversal also counts repeated installations of a cell across the route.
Set max_cell_reloads to fail routes with excessive streaming churn. Zero
permits initial loads only. Counts include movement and settling, and each
repeat is attributed to the stop where the installation was observed.
Each stop also lists repeated cells and their counts in coordinate order.

Authored box distance limits are stored in scene versions 55 and 56
(inline and terrain bundle respectively). They load into PlaySession and
require two dynamic box bodies. Equal bounds form a fixed distance limit.
World exports retain limits within one cell and reject links across cells.
Prefab capture and the separate rigid-box preview reject these limits until
their constraint handling is implemented.

The headless runner samples absolute distance-limit errors and fingerprints
the authored limits and sampled distances. Use --max-distance-limit-error
UNITS to fail a run when the peak exceeds a chosen tolerance. The initial
scene is included in the peak, even if the first tick resolves the error.

Dependency-triggered model reimport uses the asset registry's reverse graph.
Source discovery uses bounded filesystem batches and can run on an editor worker.
The synchronous catalog API collects the same batches for command-line callers.
Discovery has no fixed total entry or model count. Completed catalogs still
occupy memory proportional to their contents. Registry files stream bounded
records through buffered IO, with atomic replacement on save and compatibility
with the existing text format. Aggregate asset, byte and edge counts have no
fixed cap. Individual dependency records remain bounded and the graph resides
in memory. A separate disk-backed source catalog stores pages of 256 records
with an offset index and an eight-page LRU cache. It supports bounded page reads
and streaming searches through the asset library and CLI. The editor can open
this catalog and read visible records on demand. Selecting a record installs
only that source in the existing inspector and import paths. Search runs on a
cancellable worker with a separate catalog reader and retains matching record
positions. The index must be rebuilt after source changes. Bulk indexing
streams records on the registry worker and skips nonmodel entries. A catalog
read failure discards the staged registry. The live editable dependency graph remains in memory.
See [asset import](asset-import.md) for usage.
Read-only dependency snapshots store the ID table, path lookup, paths and both
edge directions on disk. Queries use a bounded row cache and retain only the
reachable result set. Export streams from the editable registry, which still
resides in memory. The editor can export and inspect snapshots independently
of its live dependency queries.

Snapshot export captures a shared immutable registry handle. Export and disk
impact inspection run on a worker and return results through a channel.
The editor permits one snapshot operation at a time and waits for an active
export before closing so the atomic file publication can finish.

The editor shares immutable registry snapshots with the indexing worker and
file watcher. Registry maps use 64 copy-on-write shards. A snapshot shares
untouched shards and dependency sets. Mutations copy the affected shards and
adjacency sets. High-fanout edits can still copy a large adjacency set.
Ordered iteration merges shard keys to preserve deterministic serialization.
Publishing swaps the snapshot and releases old large graphs off the UI thread.
Focused indexing uses the same worker. Change tracking compares only the
indexed source's dependencies and newly allocated IDs. Saved-file conflict
detection uses a streamed SHA-256 fingerprint of the published bytes.
Bulk changes can touch every shard, so a near-complete staged copy can still
coexist with the live graph during indexing.
The editor caches matching source indices for the active browser query and
invalidates them when a catalog is replaced. Visible names are materialized
on demand. Scene assets are checked separately so edits remain visible. The
cache uses memory proportional to the number of matching source entries.
The editor splits scanned models from media by moving their paths into the
respective catalogs. Model paths are stored once in the editor catalog pair.
The registry maintains a derived reverse index when dependencies change and
rebuilds it when loading a registry. Queries visit affected assets and their
dependents without rebuilding the full graph. The index consumes additional
memory and is not serialized independently of the forward dependencies.
For scene sources with matching project-relative registry paths, it imports
glTF, GLB or OBJ from a source snapshot, updates scene references and refreshes
the dependency graph. Failure leaves both in-memory inputs unchanged. Source
files and cache products are never written. A second fingerprint check detects
changes observed during the import. Separate filesystem changes can still occur
after the check.

The project-aware planner also resolves legacy absolute scene links inside the
project, including missing files whose existing ancestors can be resolved.
External links are excluded. Reimport preserves the original scene link while
using the registry's portable path for filesystem access.

Run gana_model_reimport_plan PROJECT_ROOT REGISTRY SCENE_OR_BUNDLE CHANGED_PATH
for a read-only plan. Add --verify to execute the transaction on in-memory
copies and report old and new mesh IDs. The command never saves the copies.
AssetWatch::drain_affected returns changed IDs and their transitive dependents.
AssetWatch::drain_report also preserves the direct changes separately from the
affected set in the same drain. Registry resolution failures leave changes queued.

The watcher defaults to metadata polling. AssetWatchMode::Content reads and
hashes each registered file on every poll, up to a caller-selected limit of
64 MiB per file. Oversized or unreadable files are reported as unavailable.
Content mode can detect same-size edits even when timestamps are unchanged.
Choose the poll interval carefully for large registries.
AssetWatch::issues reports the latest unavailable files by registry ID, including
size limits, paths outside the project, and IO errors. Issues clear on recovery.
Missing files are tracked through the normal change stream. Wait for ready()
before interpreting the initial issue snapshot.

Run `gana_asset_watch PROJECT_ROOT REGISTRY DURATION_MS` to observe an indexed
project and print a JSON report. Duration is 100 to 60000 ms after the initial
scan. `--interval-ms 50..60000` sets the polling interval and
`--content-bytes 1..67108864` opts into bounded content hashing. The report
includes direct changes, affected paths and current watch issues. A change
must survive two polls to be reported. The command does not write project files.

The experimental rigid-box preview loads authored center-distance limits between
dynamic boxes. It projects center positions and axial velocities during each
substep without adding angular impulses. Contact and surface correction can
leave residual limit error in crowded scenes. Rigid world diagnostics expose
the signed error and axial speed, and the rigid headless runner can enforce
`--max-distance-limit-error UNITS` over the initial state and sampled ticks.
The preview accepts 1 to 32 distance projection passes per substep, with four
as the default. More passes can reduce chain error at additional CPU cost.
Use `--distance-limit-passes 1..32` with `gana_rigid_headless` to compare
settings. The JSON report includes the effective pass count and peak error.
The report also identifies the body pair, first sampled tick and signed error
at the largest violation. Tick zero represents the authored initial state.
The ignored `benchmark_rigid_distance_limits` release test compares synthetic
64-body runs with no limits and with four or sixteen passes.
Angular constraints remain open. The default play solver remains separate.


### Streaming churn and runtime controls

World traversal reports count every installation and removal observed during
movement and settling. Route JSON accepts max_stop_installations and
max_stop_removals, including zero. Violations identify the stop and count.

WorldTerrainCache can invalidate a cell or every cell referencing an exact
verified revision. Returned scenes keep their own shared storage. Explicit
invalidation does not increment budget-eviction statistics.

AssetWatch::request_scan wakes the worker for an early scan. Requests may
coalesce and the two-observation debounce still applies.

WorldChangeHistory and StreamedWorld can restore selected source transforms
across cells as one undoable edit. Missing objects and duplicate selections
reject the entire operation.

The rigid headless runner reports peak per-tick broad-phase candidates and
contact point solves across body, terrain and mesh contacts. Optional
--max-candidate-pairs-per-tick and --max-contact-solves-per-tick budgets fail
when the corresponding peak exceeds the limit. These counters measure solver
work, not elapsed CPU time.

## Editor workspace and tool library

The Windows editor owns its custom frame, layout, tool library and selection state in
gana_editor. The default workspace reserves separate regions for the hierarchy,
viewport, contextual Details and the bottom Library. The Library routes existing
commands through workflow collections and a searchable advanced catalog. Runtime-only
capabilities are identified explicitly. This change adds no runtime or core APIs.

The current docking implementation supports side splits, a resizable Library,
bottom-docked Details and floating or detached inspectors. A general docking tree,
independent asset editors and live multiplayer diagnostics remain future work.
The [editor UX architecture](editor-ux-architecture.md) describes the interaction
contracts and delivery sequence.

## Origin-aware play checkpoints

The optional origin checkpoint envelope stores the exact f64 frame and its
rebasing policy around the existing play payload. Loading stages a session copy,
shifts scene and spatial query caches into the saved frame, validates the play
payload, and then commits the session and origin. A policy mismatch or a shift
that cannot be represented exactly as f32 is rejected. Caller-owned particle,
audio and listener histories can be shifted through `CheckpointFrame`.
Their playback clocks and external network state remain outside the checkpoint.
World overlays are returned for application by the host.

## Standalone player boundary

The `gana_player` executable depends on core scene data and the runtime.
It loads the scene and optional behavior and HLOD sidecars from the package.
The Windows presentation layer owns the window, input, audio output and UI
composition through `gana_win32`. The editor shares those platform adapters.
The player uses runtime scene, terrain, vegetation and material rendering,
with separate particle and UI presentation passes.

The editor exporter copies the sibling player executable. Build both binaries
when developing or distributing the editor. Native Linux and macOS presentation
and complete rendering parity remain release work. See the
[standalone player guide](standalone-player.md).

## Streamed presentation state

World cells own audio and particle emitters. The Windows player reconciles
their resident snapshots when the installed scene changes. Unchanged audio
voices and live particles retain their state. Eviction stops voices and drops
particles. Re-entry uses the authored start settings. The audio worker owns its
mixer under a lock and reserves bounded capacity for streamed emitters.

Vegetation profiles, mesh bindings and bound species meshes are global world
resources. Shared meshes are checked against cell copies during combination.
The play session retains vegetation upload history across cell changes and
invalidates generated sites when terrain storage or transforms change.
Regeneration uses the existing per-update budget.

## Streamed box physics

The player retains authored cell ownership for dynamic boxes. Catalog coverage
includes the owning cell expanded by each moving box's horizontal extent.
When a body crosses a cell boundary, the session records its source. The
streamer pins that source while the body is near an active observer and loads
collision around its current position. Pins take priority over distance and
share the normal residency and memory budgets. Authored constraints remain
with the source cell. Runtime constraint topology changes are rejected at
scene replacement.

The player pins cells intersecting a conservative horizontal swept footprint
for the next eight fixed steps. It rejects motion exceeding its lookahead
margin or the observer budget. Constraint impulses can change velocity during
a step, so the next synchronization checks the new velocity. Once the source
and body leave the active regions, the source can unload and the body pauses
in the bounded cache. Returning near either location reactivates it.

Play checkpoint version 3 stores resident and suspended bodies, buoyancy and
solver settings. Restoration validates resident body definitions and authored
constraints before committing. Resident bodies absent from the checkpoint
return to their authored initial state. Suspended definitions are checked on
re-entry. The combined body budget is 4,096.

Version 4 also stores the source cells of migrating bodies. The player checks
that each pinned source contains its indexed body when it loads. This keeps
authored components and constraints together without relocating world files.
Scene cameras and cinematic timelines remain global across resident snapshots.
The player streams around the character and the active camera within the same
budgets. A camera cut can pause presentation while required cells load.
Changing global camera or timeline definitions during streaming is rejected.

## Streamed origin frames

The standalone window tracks the character with a 1,024-unit grid and a
2,048-unit threshold. At a frame boundary it shifts the session, resident and
suspended bodies, collision caches, camera history, particles, audio and listener
history together. The audio worker is locked only during the shift. Terrain
presentation caches are rebuilt in the new frame.

The catalog, cell ownership and source files remain in world coordinates.
Observers and body crossings are converted to world coordinates for queries.
Each newly installed snapshot is localized to the current frame. Global camera
and cinematic definitions are retained for consistent localization across shifts.
The authored scene still uses f32 positions. The implementation rejects origins
and shifts that cannot be represented exactly in the supported frame contract.

Headless hosts can call `rebase_streamed_origin_with_effects` explicitly and must
localize subsequent snapshots with `localize_streamed_scene`. Use the origin
checkpoint envelope when saving a rebased session. Loading the envelope coordinates
the frame change with caller-owned effects. Plain saves and loads reject nonzero
streamed frames. The standalone headless tick helper does not schedule rebases.

## Reference world fixture

The runtime generates aligned heightfields from a shared world-space noise
field. Normalized paint weights assign shore, grass and rock layers by height.
The fixture exports terrain bundles, water, a seeded vegetation profile and
interactive runtime resources through the normal world exporter. The traversal
tool checks every tile along generated outbound and return routes, including
peak cell memory budgets. The [reference world guide](reference-world.md)
records measurements and remaining acceptance work.
The player walk verifier drives the normal character controller through a
serpentine route, waits for streamed cells and coordinates origin shifts.
Its JSON report measures simulated travel and estimated resident cell memory.
It runs without a renderer or audio device.

The headless player installs persistent transform overrides through the
streamer and refreshes collision before advancing. Its checkpoint combines
play state, origin and the active overrides. Restore validates a candidate
session and installs the world overlay before committing it. A failed overlay
installation leaves the session and origin unchanged. The caller's edit history
is cleared only after a successful restore. Headless origin operations assume
no external audio or particle state. Interactive hosts use the effect-aware
operations and coordinate their presentation state explicitly.

## Streamed cell HLOD

The offline world HLOD baker groups static geometry per owning cell and stores
separate proxy meshes with source signatures. An optional conservative mesh grid
can reduce triangles. The player validates sources against the resident cell,
localizes proxy anchors to the current origin and selects proxies with distance
hysteresis. Changed sources fall back to original geometry. Simulation and
collision continue to use the original scene. Graph-controlled scenes bypass
proxies to preserve per-object visibility. The bounded proxy cache uses serialized
file sizes as its accounting unit. The Windows player snapshots the resident
scene and cell sources when the generation or origin changes. A dedicated worker
loads and validates proxies and builds the selection tree. It keeps only the
latest pending request and rejects superseded results. The presentation thread
uses original geometry until a matching result is ready. Cancellation is checked
between cells and cannot interrupt an active file read. Snapshot cloning and
GPU uploads still occur on the presentation path. Headless verification retains
the synchronous preparation API.

The optional version 2 world HLOD index adds two child proxies beneath a cell
root. The baker partitions static members along their widest horizontal extent.
The root contains all source geometry, while its direct membership retains one
source object and the children partition the remainder. This keeps group
membership disjoint for the shared HLOD selector. Root and child meshes share
one cell file and cache entry. Source signature validation covers the entire
cell before any level is installed. Version 1 single-level bundles remain valid.
This hierarchy is confined to individual cells. Optional distant scenery uses
only cell roots for unloaded cells. A quantized camera-region key limits refresh
frequency. The worker reads and validates source cells without installing them
in simulation, skips persistent overrides, and produces separate render-only
objects with collision-free IDs. Resident generation, origin and override revision
changes invalidate the prepared scene. Camera-region changes can retain the
previous scenery until the replacement is ready. The planner limits attempts
and estimated unique mesh bytes. Source decoding, cache and GPU memory are
additional costs. Graph-controlled scenes continue to bypass HLOD.

The optional cross-cell bake combines validated cell roots into fixed 2-by-2
region roots stored in a separate sidecar. Each record binds the constituent
cell mesh IDs and anchors. The distant worker selects a region only when all
members are available and match the current origin. It uses the region beyond
the configured distance plus its bounding radius. Missing, changed or corrupt
regions retain individual cell proxies. The extra cross-root cache has a
64 MiB serialized budget and selected roots have a separate estimated mesh
budget. Resident gameplay and collision remain unchanged.

The headless speed verifier uses the streamed character collision path at
configurable travel speeds. It can select resident HLOD proxies and enforce an
estimated cell memory ceiling before each simulation tick. Its temporary speed
setting is restored on success and failure. This provides a repeatable streaming
probe without claiming vehicle dynamics or rendered performance qualification.

The separate kinematic vehicle controller uses signed throttle, braking and
bicycle steering. It sweeps a conservative yaw-dependent box against scene
collision, samples ground normals and limits step height. The host applies
origin shifts to the vehicle pose alongside the play session. The headless
vehicle verifier follows reference-grid waypoints while loading collision cells
and enforcing an optional estimated residency budget. It rejects dynamic
bodies because it does not advance the session's physics. The controller has
no tire, suspension or rigid-body dynamics and is not wired to interactive
driving or checkpoints.

The vehicle verifier can also evaluate resident HLOD selection at the vehicle
pose. It rebuilds the selection tree when residency or the local origin
changes. Source collision remains authoritative. Graph-controlled scenes
currently reject HLOD probing. Selection counts do not measure rendered cost.

The standalone Windows player can opt into streamed quick saves with an explicit
world identity and save directory. The live restore stages session state, checks
the saved character's immediate collision cells and installs the world overlay
before committing the origin. The host holds the audio lock for spatial changes,
waits for streaming and rebuilds presentation caches. Particle and audio clocks
restart after the restore. Camera and migrating-body residency are checked on
the following sync. Checkpoint IO is synchronous.

The editor authors box distance limits by selecting a source and clicking a
second solid box in the Scene list. At least one endpoint must be dynamic.
The inspector exposes both bounds and removal on either endpoint. Candidate
edits validate before an undo checkpoint is committed. Removing a collider
or object prunes connected limits. Hierarchy duplication copies limits whose
two endpoints are both inside the duplicated subtree. Prefab capture and
cross-cell export remain unsupported for these constraints.

Authored box collision filters store an object ID, membership bits and mask bits.
Unspecified boxes accept all groups. Solid rigid preview pairs require both
masks to accept the other membership. Filter records survive scene and bundle
serialization and world partitioning. Scene formats 57 and 58 carry the
records, with 58 using external terrain documents. The translational play solver
uses the same symmetric masks for dynamic and static box pairs, including
continuous sweeps. Terrain, mesh surfaces, character movement and triggers
retain their existing behavior. Explicit spatial queries retain their own
query masks. Prefabs preserve filters through capture, placement, application
and linked synchronization. Filter changes share the box collider override
property. Unfiltered collider hashes retain their previous values.

The object inspector exposes hexadecimal membership and collision masks for
solid boxes. Reset removes the authored record and restores all groups.
Edits use scene validation and undo checkpoints. Duplication and terrain
scatter copy masks to new object IDs. Deleting objects or removing their
box collider removes the corresponding filter. Trigger boxes retain their
stored masks for later use when switched back to solid.

The editor maintains a bounded vegetation stream per rendered scene. It
rebuilds the stream when the profile, mesh bindings, or transformed terrain
changes. Visible batches use the editor mesh and instancing paths, with
individual draws as a fallback. A timer requests frames only while generation
is pending. Density-map authoring is integrated with the scene.

Scene formats 59 and 60 store an optional world-space vegetation density map
with inline or external terrain respectively. Older scenes retain full density.
The runtime combines the saved mask with the caller density function and
invalidates resident chunks within changed interpolation bounds. The editor
paints a shared scene mask through terrain hits in world space, with one undo
checkpoint per stroke. New grid space defaults to full density.

Editor directional shadow passes include generated vegetation within
the streaming distance, including casters outside the camera frustum. The
shadow fit includes their light-space bounds and the cache key tracks their
transforms. Textured opaque vegetation uses a 0.5 alpha cutoff in both scene and
shadow passes, per material run. Transparent material factors retain their
existing handling. If the preview shader is unavailable the compatibility
path may render solid silhouettes.

## Standalone directional shadows

The player renders scene geometry, streamed terrain and resident vegetation
into a camera-local directional depth map before the material pass. The
projection is snapped to light-space texels. The material shader applies
slope bias, a 3 by 3 PCF filter and an edge fade to directional light only.
Shadow quality selects 512, 1024 or 2048 pixels. The scene shadow switch
disables the pass. Blended materials do not cast opaque shadows, and
opaque textured surfaces use a 0.5 alpha cutoff.

The shadow target restores framebuffer, viewport and depth state after
submission. The player maintains separate scene and terrain caches for the
shadow pass. This is a single local map with an 80-unit radius and a
200-unit depth extent on either side of its center. Distant shadows and cascades remain future work. The WGL
draw smoke compares receiver pixels with and without a shadow and checks
that transparent casters leave the receiver lit.

The player reuses the complete directional map when its view, caster
transforms, visibility, materials, shared mesh and terrain storage,
vegetation settings, density and world origin remain unchanged. Terrain
chunk changes and pending vegetation generation keep the map dirty.
Failed submissions discard the cache key. The player anchors the view and
LOD inputs to a 32-texel world grid, allowing nearby moving views to share a
map. The same projection is used for depth and sampling. Crossing a grid
boundary, changing the camera direction or changing casters refreshes it.
Separating static and dynamic maps remains open.
The exported-player smoke checks a repeated submission for a cache hit.

## Content scale and resource ownership

The [production bottleneck audit](production-bottleneck-audit.md) identifies
current storage and residency constraints. The intended architecture uses stable
asset identities, independently cooked products and partitioned world records.
The editor should expose source dependencies and import diagnostics. The runtime
should load the required products without loading the editor or the whole project.

Resource policies should account for CPU, GPU and transient memory, prioritize
visible work, and recover when resources leave the working set. Projects should
be able to select hardware profiles and override budgets. Input validation and
device limits remain necessary. Report the owner and reason for a rejected
operation, and provide a partitioned or lower cost path where supported.
External asset storage and coordinated eviction remain planned work.

Scene bundles now store nonterrain meshes in separate revisioned documents.
The manifest references each document by mesh ID and content fingerprint.
Updates write documents before replacing the manifest, preserving prior
revisions for existing readers. The editor exposes bundle creation and opening
from the File menu. Mesh documents use lossless compression when beneficial,
with fingerprints based on the decoded text for compatibility. Budgeted bundle
loads stage mesh and terrain documents before scene assembly. The assembled
scene still retains all its meshes. Native binary cooking, shared storage across world cells and
incremental mesh residency remain open work. See [scene size inspection](scene-size-inspection.md).

OBJ source parsing and inspection now read bounded statements from a buffered
file. Large OBJ cache and reimport paths use a streamed source fingerprint and
check it again before returning. Material dependencies remain bounded in-memory
snapshots. Geometry limits and glTF source limits remain in place. See the
[asset import guide](asset-import.md#wavefront-obj) for the stress test and limits.

GLB inspection reads the JSON chunk and skips binary data. Import reads the
binary chunk separately and transfers its allocation into the buffer list.
External buffers and GLB binary chunks share the 128 MiB total buffer budget.
Large GLB cache and reimport paths check a streamed source fingerprint.
Buffer views remain memory resident during conversion. See the
[large source guide](asset-import.md#large-gltf-and-glb-sources).

The static model section importer partitions triangles in source order and remaps
vertices into engine-sized meshes. glTF imports bake node transforms. OBJ imports
stream statements and calculate smoothing across section boundaries before
partitioning. Conversion retains geometry in memory and uses explicit source
budgets. The editor places linked sections atomically and
the command-line tool writes a scene bundle. Scene format 62 stores section
indices and counts alongside source links. Manual reimport replaces the group
atomically, retaining instance transforms and rejecting changed counts.
The section bundle CLI retains canonical source links when section IDs are
distinct. Identical meshes are written as baked instances with a warning.
Dependency-directed and CLI reimport process each section group as a unit.
The background editor worker checks the source fingerprint and rejects stale
scene links. Registry refresh checks that fingerprint again before publishing
the updated dependency graph. See
[sectioned models](asset-import.md#sectioned-static-models).

## Verified world mesh pages

World asset bundles externalize mesh documents per cell. A bundle reader captures
the manifest revision and can verify and decode an individual mesh. Staging accepts
only matching verified revisions. The world loader optionally reuses these meshes
across cells with an LRU cache bounded by serialized bytes and estimated decoded
heap bytes. The cache is separate from cell residency and GPU budgets. Eviction
releases cache ownership while scenes may retain shared mesh allocations.

Editor world export writes asset bundles. The player and editor preview enable
the cache with 64 MiB serialized and 128 MiB estimated decoded budgets. Oversized
pages bypass the cache and still load through the cell budget. The editor preview
shows cache usage and reuse counts. Inline cells remain compatible and do not
provide separately reusable mesh pages. This is cooked scene paging across cells.
Source conversion still retains geometry in memory. See the
[world guide](reference-world.md) for export and measurement commands.

## Player GPU resource retention

The Windows player retains mesh buffers for the current draw plan in its main
and shadow renderers. Vegetation uses the same policy for its own draw plan.
This can cause uploads at visibility boundaries. The complete-chain texture
device supports a shared frame boundary across shadow, scene, vegetation,
particles and UI. Under pressure it evicts least recently used textures from
earlier frames. Textures used in the current frame and all keys in the current
material are protected. If the current frame cannot fit, the upload reports a
budget error. A failed upload may leave earlier evictions in place. Devices
that never begin a frame retain strict budget behavior.

The world preview reports an estimated GPU payload total for main and shadow
mesh and instance buffers, vegetation buffers, complete-chain textures and
the shadow depth image. The depth image estimate uses four bytes per pixel.
Driver overhead, other framebuffer attachments, transient allocations and
other presentation resources are excluded. This estimate is not device-wide
VRAM usage. Aggregate budget enforcement and hardware pressure validation remain open.

## Render-only terrain snapshots

World rendering builds a snapshot containing the mesh assets referenced by
draw batches, generated terrain and requested HLOD proxies. Scene objects,
authoring documents and simulation data stay in the source scene. Batches
already contain world transforms and material overrides. Terrain mesh ID
collisions are checked against the source scene. The public world preparation
methods retain their full-scene snapshot behavior for existing callers.

A synthetic Windows release benchmark with 4,000 metadata-only objects and
a 1,000,000-byte graph string took 25.6 ms for 20 full snapshots and 12.9 ms
for 20 render snapshots after warmup. Both paths also perform terrain and
visibility preparation. This single run does not measure GPU time or general
scene performance. Run it with `cargo test -p gana_runtime --lib --release render_snapshot_preparation_benchmark -- --ignored --nocapture`.

## Player local lighting policy

The Windows player defaults to a bounded uniform selection of four point and
four spot lights per view. Selection diagnostics count eligible, selected and
omitted lights independently for each type. Eligibility uses the conservative
view test and a positive finite score. The world preview shows the active path
and uniform omissions. These counts describe the uniform selection only.

The optional clustered player path prepares a camera-centered grid of 16 by 8 by
16 cells, each 8 units wide, with a 32 MiB GPU payload budget. Fragments outside
the grid use the uniform selection. A preparation or capability failure logs
the reason and switches to uniforms for the rest of the session. The grid
reuses its GPU snapshot when inputs are unchanged. Clustered local shadows
remain outside this path. Dense scenes and moving cameras still require
hardware profiling.

## Player profiling and transfer accounting

The opt-in player frame profiler combines nonblocking OpenGL elapsed queries
with CPU render submission, main-thread residency work and wall time through
presentation. The instrumented GL devices report upload groups and requested
payload bytes through a thread-bound capture scoped to rendering. This keeps
normal rendering free of timing queries and avoids forcing GPU completion.
The counters describe submission costs and exclude driver memory, background
worker time and allocations without initial data. Streamed worlds separately
retain bounded samples of worker queue and load execution times, alongside
end-to-end installation latency. See the
[player guide](standalone-player.md#frame-profiling) for the CSV fields.

The player directional shadow path snaps its camera position to a world grid
whose spacing is 32 shadow map texels. Projection and terrain and
vegetation LOD inputs use the same snapped position. Cached maps are reused
only when the shadow view and caster snapshot match. This permits sub-grid
camera movement to reuse a map. Moving casters, changes of light projection,
and grid crossings still refresh it. The grid adds a small position
quantization error and does not extend the shadow coverage distance.

## Terrain rebuild scheduling

Terrain caches can bound the number of geometry and render-mesh builds per
prepare call. New chunks, edited chunks, border-normal changes and LOD changes
share the budget across terrain objects. Deferred resident chunks keep their
previous meshes until replacements are ready. Height edits invalidate cached
LOD errors immediately, and the rebuild queue survives subsequent calls.
The Windows player and shadow renderer use a budget of 16 builds per prepare.
Surface baking and seam-normal calculation remain outside this budget.
Terrain surface data is generated independently of the full heightfield mesh
and shared by the full-mesh and chunk paths.

Seam normals are cached per connected group. A changed transform, mesh binding,
heightfield backing storage or explicit invalidation refreshes the affected
group. Replacements are published only after all changed groups succeed.
Only objects with changed border normals receive cache updates. Selection
resolution scans scene objects once per layout rather than once per object.
Runtime checks reuse cached terrain-asset indices and verify their mesh IDs.
Surface baking has a separate row budget. Shared seam normals can also be
calculated under a candidate-sample budget.

Terrain instances share baked surfaces through a weak runtime cache keyed by
immutable paint and layer inputs and dimensions. Height-only edits can reuse a
surface even when the mesh ID changes. Surface keys are process-local and the
surface retains its source inputs while alive. Changed paint or layer storage
requires a new bake. A supplied surface is validated before replacing a render
cache surface. Unused surfaces are released when their last cache is removed.

`TerrainSurfaceBake` can resume texture generation in row-sized steps. The
player and its shadow renderer each use a separate 64-row budget per prepare.
Runtime caches keep the previous surface and meshes while an edit is baking.
New terrain becomes available after its bake finishes. Obsolete pending bakes
are discarded when their inputs leave the scene. Row counts cover pixel work,
including weight texture generation. Texture hashes advance with each batch.
Finalization transfers the pixel buffer without copying it. Small material flags
and surface assembly remain synchronous.
The runtime reports processed rows and deferred objects. Player smoke checks
wait for deferred surfaces before checking visible geometry.

`TerrainSeamBake` snapshots aligned tiles and visits shared edge and corner
samples in resumable steps. It uses pair intersections to avoid indexing every
outer border. Candidate counts include repeated corner encounters. Runtime seam
groups stage replacements and publish them together after every group succeeds.
Changed inputs discard stale work. Resident terrain remains visible while a
group is pending. Frame-budgeted caches allow 1,024 candidates per prepare.
Seam groups remain explicitly configured through the runtime API. `finish_shared` transfers generated
normal maps into immutable, dimension-tagged sets. Runtime and render caches
share their samples through reference counting. External normal maps are
validated when constructing a set, and cache installation checks dimensions.
Final installation of changed group entries remains synchronous.
Layout validation and seam construction share a single touching-pair search.
Border normal changes mark only resident chunks containing changed samples.
Chunks sharing a sample are both marked, and existing pending edits are retained.

Runtime seam setup passes already resolved objects and terrain assets to the
validated `TerrainSeamSetup::from_assets` path. This avoids rescanning the scene
for each group. Seam snapshots retain only height samples and grid metadata.
Paint and material edits preserve completed and in-flight seam work when mesh
bindings and transforms remain unchanged. Runtime
publication queues changed storage once, and the render cache merges sorted
border samples to determine which chunks need rebuilding. Equal values adopt
the new shared storage without rebuilding geometry.

`TerrainSeamSetup` validates tile pairs in resumable steps before constructing
the normal bake. The frame-budgeted runtime allows 4,096 pair checks per prepare
across all groups, independently of its 1,024 normal-sample budget. Bindings,
transforms and alignment can be validated incrementally. Pair discovery is
published only after validation succeeds. Segment construction also advances in
resumable steps, with a shared budget of 256 touching pairs per prepare.
Neighbor lists are allocated only for touching tiles and retain sorted order
as pairs are processed. Placement validation
and grid assignment share 64 tile operations per prepare. The runtime captures
64 immutable tile inputs per prepare across groups. Captured height snapshots
are checked against the current scene and stale work is discarded. Initial
buffer allocation remains synchronous. A tile-ID heap maintains order during
validation and emits aligned tiles in ascending ID order without a final sort.
Duplicate IDs are rejected during ordered emission.

The render cache compares the union of old and new border coordinates in
resumable steps. It retains active normals and stages affected chunk coordinates
until comparison completes. Replacing the target discards unfinished work.
The frame-budgeted runtime shares 1,024 comparisons per prepare across caches.
Equal values adopt the new storage without invalidating geometry.

Unpainted terrain samples its default layer weights directly during surface
baking. The weight texture is generated in budgeted rows without allocating a
separate heightfield-sized array of default weights.

TerrainSeamPublisher converts completed tile results into shared normal sets in
resumable steps. The runtime shares a 64-tile publication budget across groups.
After every changed group completes, only changed entries are installed and
removed objects are cleared. Final map installation and selection scans remain
synchronous.

Unchanged terrain seam selections compare cached object indices, transforms,
mesh bindings and height storage directly. Temporary selection vectors are
created only when the cached comparison fails. Reverted edits discard pending
seam work. Scene reordering still triggers index resolution.

Vegetation density snapshots share samples until edited. Up to 32 mutations retain revision identities and sample bounds. Ancestor comparisons scan the union of changed regions and expand actual differences for interpolation. Undo and redo record revisions. Unrelated snapshots, divergent branches and expired history use a full scan. Revision metadata is excluded from equality and serialization.

Vegetation streaming caches the ranked desired chunks for unchanged observers. Completed selections return immediately until observers, profile or residency change. A single moving observer uses a bounded nearest-chunk heap with the same distance and coordinate ordering as the multi-observer path. Selection still examines the search rectangle when the observer moves.

Vegetation scatter reuses five rolling rows of deterministic site samples for spacing checks. Scratch storage is bounded by using direct sampling for regions wider than 8192 sites. Neighbor checks and output order are unchanged.

Vegetation batch validation uses a hash set for site uniqueness. Batches retain deterministic object ordering. Frustum preparation first tests a conservative origin-centered mesh sphere, then tests transformed bounds for remaining instances. Fully sized groups transfer their instance storage directly into the output.

Player frame profiling uses separate nonblocking timestamp rings around the shadow and vegetation passes alongside the frame elapsed query. It records CPU submission time and delayed GPU command intervals by frame ID. Missing samples remain blank. The intervals may include CPU-induced GPU idle time.

Culled vegetation batches can be reused when stream revision, observers, origin, frustum, instance limit and mesh bindings match. The cache activates after a repeated view and retains at most 64 MiB of instance payload. Larger views still render normally. Stream changes replace the revision identity.

Scene profiling can translate the render camera over a deterministic XZ segment without rebasing the scene or moving the character. The profile uses fixed simulation steps and ignores interactive movement and pointer input. Streamed world gameplay does not use this camera-only route.

The default editor dock stacks Scene above Details in the right sidebar. Local light selection uses contextual property rows. Content is an independent bottom drawer opened on request. Layout version 8 migrates older layouts to the shared right sidebar with Content closed.

The editor heightmap preview plans tiles with the core grid validator. A worker builds the scene transaction and the editor checks the source scene before installation. Base data estimates exclude caches and GPU allocations.

World scene partitioning copies virtual material references with each cell's
mesh dependencies and retains vegetation mesh references globally. Combining
resident cells deduplicates identical channel bindings and rejects conflicting
manifests. References remain project-relative.

Portable world export stages the runtime world bundle and uses the asset layer
to copy and verify virtual texture products before publishing the directory.
The runtime library remains independent of asset import. Use
`cargo run -p gana_player --bin gana_world_export_portable -- SCENE_OR_BUNDLE NEW_DIRECTORY CELL_SIZE`
and optionally supply `--asset-root DIRECTORY` for project-relative products.
The runtime-only export command rejects virtual bindings during export.
The Windows streamed player and read-only world preview resolve products from
the canonical world root. A cancellable worker prepares roots and tables, and
the render thread installs GPU resources with a per-frame operation budget.
Bindings for known manifests can change without discarding resident pages.
New manifests rebuild the registry. GPU traversal qualification remains open.

## Scene scale and resource pressure

Scene files and bundle manifests no longer have a fixed aggregate byte or object
count ceiling. The editor and runtime use a shared chunked reader with optional
cancellation. Bundle terrain assets are indexed by identity, and binary PGM
terrain can be tiled beyond the former 4,097-sample axis bound. Per-document
validation and device budgets remain in force. The current scene codec and
terrain importer still materialize data in memory. Incremental storage and
representative streaming qualification remain open under W01. See the
[scene scale evidence](engineering-evidence/scene-scale.md) for tests and limits.
