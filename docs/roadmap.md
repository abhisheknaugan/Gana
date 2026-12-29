# Development roadmap

WAV and Ogg Vorbis attachments persist as fingerprinted project-relative streamed assets. Bundle saves
and player exports include the referenced files. See the
[audio streaming evidence](engineering-evidence/streamed-audio.md) for supported
layouts and remaining codec and device qualification work.

Virtual texture streaming now drops obsolete camera requests and protects
visible resident pages from eviction. The [moving GPU tests](engineering-evidence/texture-anisotropy.md)
cover upright and grazing panels with upload and timing measurements.

Virtual texture requests now use perspective-correct triangle UV gradients,
including rotated and sheared mappings, within a bounded projection budget.
Incomplete estimates request full detail before residency coarsening.

Virtual material textures now use bounded four-tap anisotropic filtering.
The page planner accounts for grazing footprints and filter neighbors.
The [sampling evidence](engineering-evidence/texture-anisotropy.md) records
the GPU fixture and remaining scene qualification.

Material textures now request hardware anisotropy in the editor and runtime.
The [GPU sampling evidence](engineering-evidence/texture-anisotropy.md) covers
the supported path and the remaining qualification work.

Runtime shadow submission now skips blended material ranges and their texture
preparation. GPU depth readback verifies mixed materials and overrides.

Editor directional shadows now respect base-texture cutouts and blended
material runs on ordinary and instanced meshes. GPU readback covers both paths.

Editor cascade depth bounds now snap outward to reduce shadow map rebuilds
during small camera movements along the light axis. Projection reuse is covered
by the [shadow evidence](engineering-evidence/runtime-shadow-cascades.md).

Editor and runtime shadows now share nine-tap filtering and radial cascade
selection. The [shadow evidence](engineering-evidence/runtime-shadow-cascades.md)
includes GPU comparisons on sloped receivers. Motion qualification remains open.

Editor reflections now use the runtime's directional cloud field. The
[HDR material comparison](engineering-evidence/material-ggx.md) checks 768
settings across texture channels, local lights, fog, wetness and camera rotation.
Moving scene parity remains open.

Direct and HDR sky rendering now share the same highlight compression.
The [GPU comparison](engineering-evidence/sky-tone-parity.md) covers editor and
runtime sky output across exposure, cloud and camera settings. Full image
parity remains open under R05.

Water wave rendering now follows simulation time in the Windows player. Depth, shoreline interaction and representative qualification remain open. See the [water evidence](engineering-evidence/sky-water-rendering.md).

Runtime directional shadows use three distance cascades with independent tile refresh. The [shadow evidence](engineering-evidence/runtime-shadow-cascades.md) tracks GPU cost and visual qualification still required.

The active direction is the [engineering reform](engineering-reform.md). Its [goal register](engineering-goals.tsv) tracks construction, integration and qualification. The V1 material below is retained for historical reference.

Direct material lighting now uses height-correlated Smith GGX and filtered
roughness. The [HDR calibration](engineering-evidence/material-ggx.md) covers
32 settings. Moving textured surfaces and GPU cost still need qualification.

The OpenGL runtime now supports explicit HDR scene-probe capture and
box-projected material reflections. One probe can be authored in Environment
Details and captured by the Windows player and streamed preview. Editor preview,
streamed gameplay capture, multiple probes and representative GPU qualification
remain open under R03.
See the [probe evidence](engineering-evidence/local-reflection-probes.md).

Scene scale work has removed the historical aggregate byte and object ceilings.
The [scene scale evidence](engineering-evidence/scene-scale.md) records the
functional tests and remaining streaming work under W01.

Weather keys now persist with scenes and can be edited and previewed in the
Windows editor. The player samples the schedule for sky, fog and surface wetness.
Precipitation, wind response and full weather acceptance remain open under V1-08.

An opt-in alpine showcase generates a continuous mountain basin and lake with
denser terrain sampling, atmospheric fog and configurable clouds. It provides
a visual development target for V1-08 and V1-09. Cinematic asset quality and
rendered traversal qualification remain open.

The [version-one scope](v1-scope.md) is the release contract. The milestones and checks below describe implementation work and current evidence. Use the scope's delivery sequence and acceptance gates when selecting the next work. A checklist percentage does not measure release readiness.

The [release gate catalog](v1-release.json) and [checklist routing](v1-check-routing.json) connect the roadmap to V1 acceptance. Update them alongside implementation and follow the [progress workflow](progress-workflows.md).

The [V1 readiness review](v1-readiness-review.md) records observed blockers and the next verification steps.

The [production bottleneck audit](production-bottleneck-audit.md) records
capacity limits, resource pressure risks and seven delivery workstreams.
Windows player and world preview now render the shared procedural sky when
enabled. A hidden OpenGL readback checks sun direction, camera and exposure.
Height fog is editable in Environment lighting and persists in scene format 65.
The editor and Windows material shaders apply it to geometry. Matched visual
captures, other runtime targets and weather integration remain open under R01.
V1-04 and V1-05 use a maintained reverse dependency index for reimport queries.
Source discovery runs in batches on a cancellable editor worker without fixed
total entry and model counts. Registry IO streams records without aggregate
asset, byte or edge caps. Partitioned catalog metadata and larger project
validation remain open under B03.
The asset library and CLI can build and query disk-backed source pages.
The editor opens these pages for browsing and individual source inspection.
Bulk indexing streams disk-backed records. Read-only dependency snapshots
support disk-backed impact queries. Registry snapshots share unchanged shards.
Snapshot operations run in the background. Editable registry residency and
representative project validation remain open under B03. A synthetic
250,000-asset layered graph now exercises snapshot edits and disk queries.
The checked-in sample workflow covers source decoding, watching and relinking.
A filesystem benchmark covers 1,000 replicated models with shared dependencies.
Watcher scans now update the baseline in place without rebuilding a full stamp map.
An offline PNG converter produces individual tiles from sources up to 4096 pixels
per side. Automatic tiled material sampling remains open under B04.
Virtual texture products now feed the runtime page cache and OpenGL page device.
Opt-in base-color and shadow sampling now resolve and filter across atlas pages.
The material shader supports simultaneous virtual base-color, normal,
metallic-roughness, emissive and occlusion channels. An optional background reader
queues checked pages and leaves GPU uploads on the calling thread. The content
inspector builds color, normal and data products in the background. Scene
documents preserve validated material references and the asset layer resolves
their manifests. Opt-in scene rendering binds registered virtual channels.
The inspector assigns and removes validated virtual material maps with undo.
The viewport streams projected pages through the shared GPU atlas and retains
background-loaded preview mips as an initialization fallback. Scene bundles copy checked
virtual products for relocation. Game export includes these products, and the
standalone player streams projected pages with shared atlases and separate tables.
Windows editor shader readback verifies streaming and depth binding. Manifest
resolution, root reads and initial table generation run on a cancellable worker.
GPU installation is spread across frames. Production GPU qualification remains open.
Page changes now update affected table regions, with full-table comparison tests
and Windows GPU readback coverage. Coarse updates and sustained GPU workloads
still require qualification.
The player frame profiler now records virtual texture preparation, upload
payloads, evictions and residency. A disk-backed moving GPU reference exercises
the standalone runtime path. Broader hardware and sustained pressure remain open.
The planner merges repeated UV demands and allocates scarce page shares by
stable coverage bands. Multi-texture visual quality remains open under B04.
The editor reuses source search results across browser pages.
Model and media catalogs now share ownership by moving entries into separate lists.
Prioritize asset storage, coordinated residency and representative measurements
alongside the V1 gates. The [named limit inventory](engine-limit-inventory.tsv)
is checked in CI and requires review when Rust limits change.
The player profiles complete-chain texture residency and pressure. The
OpenGL cache uses an ordered usage index for eviction across shared passes.
Mock traversal covers returning to a previously evicted area. Hardware
qualification of sustained traversal remains open under R04 and R11.

The [progress dashboard](https://abhisheknaugan.github.io/Gana/progress.html) tracks named checks within features. Update `docs/progress.json` when feature behavior changes, and add an evidence path and symbol for each verified check, then run `python tools/build_progress.py` and commit the generated files in `site` and the status SVGs in `docs`. Run `python tools/build_progress.py --check` to check for stale output. The Pages workflow validates and publishes the dashboard on pushes to main.

The levels below define the intended scope and order. A feature is complete when its behavior is implemented, tested and documented. Work can cross levels when a dependency requires it. Record the reason and keep the original deliverables visible.

The dashboard percentage is the share of currently listed checks marked verified. It gives each check equal weight and can rise as verified checks are added. Open checks and total scope should be read alongside it. It is not a measure of release readiness. The map gives each system an equally sized square and divides that square equally among its checks.

## Current progress

The Windows Scene outline exposes Terrain, Lighting and Environment sections.
Named folders support nesting, drag placement, renaming, deletion and undo.
Scene format 64 preserves folder membership independently of object parenting.

The [standalone player](standalone-player.md) is a separate Rust executable.
Windows package smoke tests cover scene rendering and interactive UI.
The player can preview streamed worlds, check traversal stops and run static
streamed gameplay with terrain, collision and global UI graphs.
Object-specific graph visibility and interactions also survive cell changes.
Audio voices and live particles now retain state while their cells remain
resident. Vegetation uses global species meshes and regenerates against
resident terrain. Dynamic boxes cross cell boundaries with their source cells
pinned and collision loaded around their current positions. They pause and
resume when the relevant regions leave and return to residency. Streamed play
checkpoints preserve body state and migration records. Scene cameras and
cinematic playback stream with shared-budget observers. The standalone window
rebases its local frame as the character travels. A deterministic 10 km fixture
covers every tile in headless spatial route checks with cell memory limits.
The headless walk verifier traverses the reference tile grid and exercises
the character controller and origin shifts. A separate kinematic vehicle
verifier drives the reference grid against streamed static collision.
Interactive vehicle physics, persisted edits beyond transforms and release
validation remain open under V1-11 and V1-23.
Headless checkpoints restore streamed transform overlays and collision with
origin-aware play state.
Optional streamed cell HLOD supports static proxies with source validation and
conservative mesh reduction. Windows play prepares proxies in the background
while rendering source geometry. Optional two-level baking adds spatial child
proxies within a cell. Opt-in distant scenery draws validated unloaded-cell
roots without adding gameplay residency. Optional cross-cell roots combine
validated distant cells into fixed 2-by-2 regions. Larger hierarchies and
production-scale qualification remain open.
The speed probe exercises collision, origin shifts and resident HLOD selection
at vehicle-scale speeds with an optional cell memory ceiling. A sampled Windows
process working-set report is available for the reference fixture. Vehicle
dynamics and rendered performance qualification remain open. The separate
vehicle verifier exercises steering, braking and collision without tire or
suspension dynamics. It can also select resident HLOD proxies at the vehicle pose.
The Windows player supports opt-in streamed quick saves with origin and view
restoration, collision preflight and presentation reset. Broader world edits
and checkpoint platform qualification remain open.
The player can start from a validated world layer document. Its runtime host
supports layer edits, bounded undo and redo, and background preparation.
Layer-aware play checkpoints preserve layer metadata and resolved overrides
together. Restore validates the stack before installing it and clears undo
histories after success. Headless layer scripts exercise timed edits, undo,
redo, state assertions and checkpoint round trips through the player.
Native Linux and macOS presentation and full feature parity remain open under
V1-23.

Local save slots support serialized writers, previous-version backups, explicit
recovery, bounded catalog verification and in-memory migrations. Persistent
world transform overlays can be loaded against a world catalog and stable world
identity. Play checkpoints also restore player, graph, behavior, dynamic box
and cinematic state. Origin-aware checkpoints also include the world frame.
External systems remain outside the checkpoint. See
[local save games](save-games.md).

The Windows editor provides a resizable Content drawer for reusable assets,
top-level workspace menus and contextual asset inspection alongside Scene and Details.
General split docking and independent asset editors remain on the UI roadmap.

The Windows editor provides contextual, searchable Details sections for object
transforms, collision, material overrides, audio and particles. Numeric fields
support horizontal dragging and exact entry. Mesh and project model selection
shows metadata before explicit placement or import. See the
[editor UX architecture](editor-ux-architecture.md) for remaining accessibility,
property infrastructure and discoverability work. The [editor placement roadmap](editor-placement-plan.md) orders UI-only integration work.

The runtime and Windows viewport now share perspective camera math. Ordered
world inputs can be built from that camera, and invalid material frames are
rejected before terrain preparation. Full editor and standalone renderer
parity remains open.
Runtime follow and cinematic poses can now construct render cameras. Camera
projection and picking support origin shifts and double-precision world positions.
Play sessions can resolve the active camera with the cinematic lens and restore
the rig lens after a cut ends.
The smoothed render camera preserves its follow history on invalid lens input.

Scene size inspection accepts bundles and emits JSON with optional inline size
budgets. Cached world loads check cancellation during manifest reads and before
staging reused terrain revisions. Cancellation preserves the prior cache residency.

World export can preflight per-cell serialization and report exact byte totals
for inline or terrain-bundle storage without writing a world directory.
An optional per-cell byte budget can reject export before directory creation.
The read-only world audit decodes exported cells and checks catalog coverage,
ownership, duplicate object IDs and optional serialized-byte limits.
Optional shared-resource checks compare full resource values across cells.
The headless traversal verifier drives the streaming worker along declared
stops, checks required cells and reports memory peaks and load latency.
Optional movement samples exercise streaming between stops while IO is active.

The read-only `gana_asset_audit` command validates supported model, texture and
WAV sources across a project folder. It offers JSON output and a strict mode
for advisory import notices. Scene references and runtime behavior require
separate validation.

glTF imports support sparse accessor overrides, including sparse vertex
positions. Compressed buffer views remain unsupported.
Triangle strips and fans are converted to triangle lists. OBJ texture
coordinates accept one or two components. Mirrored glTF node transforms
preserve triangle facing.
Compatibility inspection reports omitted vertex colors and texture coordinate
requirements for material maps.
OBJ and MTL imports support continued statements, multiple material libraries
and MTL transparency.
Runtime scene ray, sphere and box queries can return ordered contacts across
boxes, meshes and terrain, with one result per object.
Scene box and sphere overlaps return depth-ordered penetrations across the
same collision sources.

Static glTF materials preserve emissive RGB factors and emissive and occlusion textures. Edit Emission R, G and B in the material inspector. Emission appears in the viewport without direct lighting. Occlusion attenuates ambient lighting. LODs and HLOD proxies retain both maps. The Windows viewport adds HDR bloom, tone mapping, FXAA and internal render scaling with saved settings and quality presets. A session-only diagnostics overlay reports CPU submission timings, internal resolution and estimated target memory. GPU timestamp queries report world and post-processing times on supported OpenGL contexts. A conservative editor occlusion grid removes fully hidden objects behind large opaque cubes. The runtime static-mesh batcher also supports conservative CPU frustum culling from a caller-supplied OpenGL projection matrix and selected LOD bounds. Imported mesh occluders and GPU-driven culling remain open. A synthetic mixed scene supports repeatable CPU and GPU profiling across three views. Profiling real production scenes and other antialiasing methods remain open. Editable procedural sky and ground lighting supplies roughness-dependent reflections and an optional sky background. Image-based lighting, local reflections and reflection probes remain open. A session-only screen-space contact-shading preview with adjustable radius and strength is available in the Windows editor. Production ambient occlusion, illumination of nearby surfaces and runtime post-processing remain open.

Inspect source dependencies in the Windows editor to see static glTF compatibility notices for material features, extensions and animated geometry. Inspection reads the document without converting it. Notices cover declared content, including unused materials, and do not guarantee a successful import.

The Windows editor prototype has a custom window frame, compact menus and toolbar, a native viewport, transform tools with snapping, command search, an inspector with a material color picker, scene parenting, undo and redo, and versioned scene save and load. Basic project settings and editor preferences are available. The graphics smoke test checks context initialization and one rendered frame.

Toolbar and contextual panel tooltips are available. The Scene and Inspector dock can move between sides or be hidden. The shared dock supports resizing, independent panel visibility and layout restoration across sessions. Inspector can dock opposite Scene, with layout restoration across sessions. Inspector can float inside the editor and save its position. Inspector can open in a native window and return to the dock. Detailed profiling and the production renderer remain open. Parenting preserves world poses by default, with explicit keep-local commands. Unrepresentable transforms are rejected without changing the scene. The prototype draws simple geometry using the system OpenGL interface.

Level 3 also supports static OBJ polygons, explicit normals and a subset of MTL factors and PNG, JPEG, TGA or BMP diffuse, emissive, normal, roughness and metallic maps. OBJ sources and dependencies can be indexed and reimported. Converted OBJ products are cached with dependency invalidation. Smoothing groups and compatibility notices are supported. Height maps and additional MTL features remain open.

Texture imports support bounded PNG, JPEG, TGA and BMP images. glTF supports PNG and JPEG images in external files, data URIs and buffer views. Terrain image imports use the same decoders with a 256 pixel per side limit.

Static glTF imports ignore alpha for opaque materials and preserve the base
factor for blend materials. Alpha masking and texture-only blending still need
renderer support and produce compatibility notices.

Level 3 includes static glTF/GLB triangle import, an in-scene asset browser, material factors and PNG base-color, normal and packed metallic-roughness previews, and smooth vertex shading. The glTF importer fingerprints declared local dependencies and caches validated binary products. Scenes retain source links for manual reimport and relinking with undo. The editor can browse a model folder, inspect dependencies and place linked prefabs with property overrides and automatic or manual sync. A bounded project registry now supports stable IDs, source moves, glTF dependency indexing and transitive impact queries through the asset API. Explicit editor indexing, background batch indexing with cancellation, registry persistence and dependency inspection are available. Opt-in metadata watching, impact reporting and explicit background reimport of affected scene sources are available. Automatic model reimport, other texture maps, nested prefabs and structural prefab sync remain open. The editor can generate and save static mesh LOD chains. The Windows player and editor select them through the runtime selector.

Level 4 has an editable world-space directional light, ambient brightness and cached directional shadow maps with an on/off switch and three quality levels in the Windows preview. The preview supports three shadow cascades. The Windows preview also supports unshadowed point and spot lights and physically based material shading. Production runtime lighting, local shadows and detailed GPU profiling remain open.

World bundles can be exported and explored in a read-only streaming preview. The runtime loads cells in the background and supports serialized byte budgets. Preview terrain uses cached distance-based chunks, and textures refine through background mip generation and bounded uploads. Large-world origin frames and polygon navigation queries are available as foundations. Runtime-wide rebasing and production world rendering remain open.

Scene audio can be attached to objects from WAV and Ogg Vorbis files, played at scene start or on interaction, and configured for looping and spatial playback. The Windows play session mixes scene audio through the output device and derives listener and moving-emitter velocity for bounded Doppler shifts. The audio inspector exposes audio attachment, shared embedded clips, playback settings and one-pass clip preview. The object inspector edits spherical reverb zones and shows their radii in the viewport. Full audio authoring and more general environmental zones remain open.

## 1. Engine foundation

- Rust workspace, modular structure, startup and shutdown
- Native window, graphics initialization and 3D viewport
- Editor camera, grid, axes and basic shapes
- Input handling, frame timing, logging and error reporting
- Automated tests and performance measurements

## 2. Basic editor

The Windows main editor has a custom frame and menu prototype with a compact
icon toolbar, dedicated material, lighting, audio, effects, scripting and
terrain workspaces, draggable tool panels, a material color picker and basic
settings. The scene graph supports a sun intensity action.
The project launcher, complete workspace management, display scaling and
keyboard focus traversal remain open.

- Selection, move, rotate and scale controls
- Hierarchy, inspector, parenting, duplication and deletion
- Snapping, undo and redo
- Scene saving and loading
- Dockable panels, shortcuts, tooltips and command search

## 3. Assets and materials

- glTF, GLB and static OBJ models, textures and asset browser
- Asset identifiers, dependency tracking and conversion
- Material assignment and editing, normal, roughness and metallic maps
- Instancing, prefabs and level-of-detail generation

## 4. Rendering

- Physically based materials, directional, point and spot lights
- Shadow maps, cached shadows and environment lighting
- Reflection probes, screen-space reflections and ambient occlusion
- Anti-aliasing, HDR, tone mapping, exposure and bloom
- Visibility and occlusion culling, GPU instancing and shader caching
- Scalable quality settings and CPU/GPU profiling
- Optional advanced lighting and ray tracing

## 5. Landscape creation

- Heightmap terrain, import and export
- Raise, lower, smooth and flatten brushes
- Terrain painting, material layers and terrain level of detail
- Vegetation painting and procedural placement
- Roads, paths, water surfaces and terrain collision
- Optional volumetric terrain for caves and overhangs

## 6. Playable runtime and physics

- Play, pause and stop mode, input mapping and cameras
- Fixed-step physics, gravity and collision detection
- Rigid bodies, triggers, raycasts and shape casts
- Joints, constraints and character controllers
- Character movement and physics debugging

## 7. Visual scripting

- Node graph editor with typed connections
- Events, variables, conditions, loops, functions and timers
- Object references, reusable graphs and engine API nodes
- Validation, breakpoints and runtime debugging
- Visual gameplay, material, animation and UI graphs
- A small exported game made without writing code

## 8. Massive open worlds

Streaming retains cell load errors and can retry a repaired cell individually.

Runtime budgets can change between updates. Reducing a budget triggers cell
selection and unloading on subsequent updates.
Streaming accepts local observers in a supplied world-origin frame. Global cell
IDs and pending tickets remain stable across changes to that frame. Coordinated
rebasing of all runtime systems remains open.
Box, mesh and terrain collision caches can now shift together with an exact
origin frame. Character, scene and rendering state still require coordination.
The physics-state helper also shifts dynamic boxes and the character. Full
play-session rebasing remains open.

Streaming exposes per-cell budget exclusions with known required bytes and
remaining serialized or decoded budgets. Unknown decoded sizes require a load.
Budget-rejected decoded loads are reported and counted separately from IO errors.

- World partitioning, background loading and unloading
- Terrain and texture streaming, large-world coordinates
- Level of detail and hierarchical level of detail
- Memory budgets, streaming diagnostics and traversal benchmarks
- World layers, persistent changes and distance-based simulation
- Vegetation density and detail scaling

## 9. Animation and characters

- Skeletal meshes, animation import and playback
- Blending, state machines and animation events
- Inverse kinematics, foot placement and root motion
- Retargeting, facial animation and visual animation editing
- Distance-based animation updates

## 10. AI and navigation

- Navigation meshes, pathfinding and dynamic obstacles
- Crowd movement, waypoints and perception
- Behavior trees, state machines and visual behavior editing
- AI debugging and distance-based updates

## 11. Audio, effects and atmosphere

- 2D and spatial audio, attenuation and mixing
- Environmental audio zones
- Particle systems, GPU particles and decals
- Rain, snow, dust, wind and weather transitions
- Sky, atmospheric scattering, clouds, fog and day/night cycles
- Water and vegetation animation

## 12. Production tools

- UI designer, menus and HUDs
- Cinematic timeline, sequencer and camera animation
- Save games, localization and debug overlays
- Project templates, plugin SDK and asset validation
- Standalone builds, packaging and crash reporting

## 13. Multiplayer

- Separate client and server runtimes
- Transport, session management and dedicated server builds
- Server authority, replication, prediction and reconciliation
- Interpolation, connection recovery and network debugging
- Multiplayer integration tests

## 14. Advanced rendering and optimization

- GPU-driven rendering and advanced visibility
- Temporal upscaling, dynamic resolution and virtual texturing where useful
- Advanced indirect lighting and water rendering
- Optional ray tracing
- Shader compilation caching, CPU job scheduling and memory profiling
- Hardware quality presets and automated performance regression tests

## 15. Production readiness

- Windows, Linux and macOS validation
- Stable releases, versioned formats and project migrations
- Plugin compatibility and license compliance
- Integration, stress, shutdown and long-running stability tests
- Large-world benchmarks and performance budgets
- Documentation, examples, contribution guidance and release automation

Optional package policies can check verified payload sizes, required files,
asset hashes and growth against a previous release. Archive comparisons and
package-bound operator acceptance reports are also available. See
[release package checks](release-package-checks.md). Clean-machine execution
and gameplay validation remain separate release checks.
Baseline comparisons can report content changes and enforce a changed-file
budget, including edits that preserve file size.

## Completion checks

| Milestone | Evidence |
| --- | --- |
| Editor | Open a scene, navigate, edit a cube, save and reopen it |
| Rendering | Render a small realistic scene with measured frame times |
| Landscape | Sculpt and paint terrain, place vegetation and water |
| Runtime | Walk through the scene and interact with physical objects |
| Visual scripting | Build and export a small game without writing code |
| Open world | Traverse streamed regions within measured memory and frame-time budgets |
| Production | Package a game and run automated checks on supported platforms |

Tests, profiling, documentation and license tracking begin at level 1 and continue throughout development. Evaluate upstream components as described in the [architecture](architecture.md).

The Windows preview has CPU frustum culling for transformed bounds. Hierarchical and occlusion culling remain open.

The viewport now caches and refits a bounds hierarchy. Occlusion culling and GPU-driven visibility remain open.

Preview LOD selection uses a 10% hysteresis band. Cross-fading and standalone runtime integration remain open.

The Windows preview caches indexed static mesh buffers. GPU instancing remains open.

The Windows preview instances repeated imported meshes with matching LOD assets. Selection and material overrides use the individual viewport path. The shadow pass batches repeated base meshes separately. Standalone runtime instancing remains open.

The preview caches instance transforms and updates small changes by range. Standalone renderer integration remains open.

The Windows shadow pass uses indexed and instanced submission for imported meshes. Cascaded preview shadows are available. Standalone runtime integration remains open.

Cascade cache diagnostics and a moving-camera benchmark are available in the Windows preview.

The Windows preview supports GGX metallic-roughness direct lighting, bilinear shadow comparisons and resolution-scaled shadow bias. Environment lighting, HDR and standalone rendering remain open.

Preview shader uniforms and shadow bindings are cached. Standalone renderer integration remains open.

The editor preview has exposure and fixed highlight compression. The runtime now provides an RGBA16F target and a fullscreen GPU tone mapper, validated against CPU reference pixels on a Windows NVIDIA OpenGL 4.6 context. The runtime primitives are not wired into the editor or exported player; a shared production renderer and automatic exposure remain open.

The preview approximates sky and ground ambient lighting. Authored environment maps and reflection probes remain open.

The Windows preview supports editable, unshadowed point lights. Production local lighting remains open.

Selected point lights show a radius guide. Lights can be selected and moved in the viewport, with separate Move and Height controls for positioning and a Radius handle for range. A local-light count benchmark is available.

Spot lights support color, intensity, range and soft cone edges in the Windows preview. They can be edited, saved and moved with viewport handles. Spot shadows and production runtime integration remain open.

Scenes can store up to 4096 point lights and 4096 spot lights. The Windows preview culls influence spheres outside the view and selects up to four of each type by estimated brightness. A small priority bonus reduces switching. Overlapping lights beyond the preview budget are omitted. Clustered lighting and local shadows remain open.

The Windows editor can create heightfields, import and export binary PGM heightmaps, and sculpt with raise, lower, smooth and flatten brushes. Sculpting supports undo. Four color layers can be painted and saved with undo. PNG color layer previews are available. Normal and roughness layers, GPU layer blending, chunked LOD, collision and streaming remain open.

The Windows viewport exposes sculpt modes, paint layers and brush radius through a contextual toolbar when terrain is selected.

The core supports world-space terrain ray hits and surface normals. The editor can drop a selected hierarchy onto terrain with undo. Rigid body collision remains open.

The core generates terrain tiles with shared full-resolution perimeter samples across detail levels. The Windows viewport, player and shadow pass render tiles, and the streamed preview retains caches across unrelated cell changes. Cross-field visual qualification and production rendering remain open under V1-09.

The Windows editor can create HLOD groups from root meshes and descendants, preview proxies and save documents. The player exports and loads these documents. Nested groups can bake combined source geometry with materials and textures, with optional conservative simplification. Background batch baking with progress, cancellation and edit conflict detection is available alongside affected ancestor rebuilding.

Select a standalone object and search Scatter selection on terrain in Ctrl+P to place up to 24 shared-mesh copies within eight units. The command skips points outside terrain and supports undo. Density and placement rules are not configurable yet.

Use Increase scatter count, Decrease scatter count, Increase scatter radius and Decrease scatter radius in Ctrl+P to adjust the scatter tool. The count ranges from 1 to 128 and radius from 1 to 1000 units. Settings last for the editor session. Slope and vegetation rules remain open.

Select terrain and search Replace terrain with hills in Ctrl+P to generate a deterministic landscape. Change terrain noise seed selects a different result for the next generation. Generation replaces the selected terrain heights and supports undo.

Increase scatter maximum slope and Decrease scatter maximum slope set the allowed surface angle in five-degree steps. Increase scatter spacing and Decrease scatter spacing set the minimum horizontal distance between placements. These settings apply to subsequent scatter operations.

Increase terrain hill height, Decrease terrain hill height, Increase terrain hill size and Decrease terrain hill size change the next noise generation. Use Replace terrain with hills to apply the settings.

Select terrain and search Draw terrain path in Ctrl+P. Click the terrain to add points. Press Enter to grade the path or Esc to cancel. Remove last path point removes the latest point. Widen terrain path and Narrow terrain path adjust the corridor width. The path changes the heightfield and supports undo.

Search Add water surface in Ctrl+P to create a finite plane. Use Move, Rotate and Scale to position it and adjust its bounds and depth. Water supports scene saving and undo. The default surface is opaque. Select it and search Toggle selected water wave preview for temporary animation. Reflections and refraction remain open.

The separate runtime crate now has fixed-step timing, action mapping and a terrain-only walking controller. Run cargo run -p gana_runtime --example walk for a headless example. Editor play mode uses the same runtime. General collision remains open.

Click Play or search Play scene in Ctrl+P to start walking on terrain. Use WASD, Space and right-drag to look. P pauses or resumes, period steps while paused and Esc stops. The scene remains unchanged when play stops. General physics and mesh collision remain open.

The runtime can query transformed box colliders and report trigger enter and exit events. The editor can add and resize box colliders, toggle triggers and save them with scenes and prefabs. Play mode supports swept box queries and character movement against boxes. The runtime also supports sphere casts against transformed boxes, including edge and corner contacts. The experimental rigid-box API supports translating capsule sweeps against oriented boxes with fixed orientation, including filtered world queries. Initial penetration is excluded from these sweeps. General rigid body contact resolution remains open.

The runtime also provides a translating box dynamics solver with gravity, static sweeps, friction and discrete dynamic contacts. Dynamic boxes can be authored in the editor and simulated in Play. Angular motion and general rigid body shapes remain open. Query bounds filter raycasts, box casts and sphere casts before narrow-phase tests.

Dynamic boxes now land on heightfield terrain using sampled contacts. Runtime character movement uses cached terrain transforms. General rigid body terrain contacts remain open.

The runtime supports fixed-distance constraints between dynamic box centers. The editor can show all collider bounds with Toggle physics debug. Joint authoring, angular constraints and contact diagnostics remain open.

The visual graph runtime supports typed connections, start and tick events, numeric variables, arithmetic, branches and signals. Graph files are versioned and validated. The editor supports node placement, connections and graph files, and can run a graph during play. Scene files store one graph and its layout. Per-object graphs, loops and debugging remain open.

The core now indexes horizontal world bounds in deterministic cells. Scene loading, background streaming and renderer integration remain open.

World streaming now reports load latency and resident memory diagnostics. A synthetic disk-backed traversal benchmark emits comparable JSON. Production rendering and representative large-world performance budgets remain open.

The runtime provides an opt-in distance scheduler and behavior-tree adapter with fixed-tick intervals, hysteresis and a bounded update budget. Scene authoring and automatic world integration remain open.

Particle runtime emitters support deterministic restart, stop and resume, conservative bounds and optional back-to-front instance ordering. Scene particle playback now samples object transforms and supports runtime controls. Windows play renders sorted camera-facing particle quads. The FX inspector exposes setup, motion and color fields with validation and undo. Textured particles and production GPU simulation remain open.

Scene format 35 stores particle emitter settings and linked prefab baselines. Placement, sync, apply and revert preserve particle components and validate scene capacity. World partitioning retains emitters with their objects. Scene playback, the FX inspector and Windows play rendering are available.

A repeatable streamed-gameplay test now exercises navigation, animation, physics and graph events in one scenario. Navigation and animation are coordinated by the test harness; automatic runtime integration remains open.

A provisional Windows Ryzen 9 7900X budget checks median results for repeated synthetic world traversal runs. Representative GPU, full-game and cross-hardware budgets remain open.

Windows play rendering now reads the simulation snapshot consistently and hides selection handles. Full renderer parity across platforms remains open.

Windows play skips offscreen particle batches before sorting and drawing. Particle simulation and extraction still run offscreen. GPU particle simulation and textured particles remain open.

Particle playback in Windows play follows the fixed simulation clock, including its catch-up limit. Per-tick emitter transform interpolation remains open.

The Windows editor can preview the selected particle emitter without entering Play. The temporary preview stops when scene edits begin.

Selected particle preview, restart and burst are available directly in the Windows particle inspector.

The particle inspector supports pausing and single stepping temporary previews.

The Windows particle inspector now offers square and soft radial sprites. Custom sprite textures and GPU particle simulation remain open.

Moving particle emitters sample a linear world-space path at each 120 Hz particle tick. Teleports and long gaps use the destination without inherited velocity. Catch-up remains bounded. The path approximates motion between scene samples.

The particle Motion tab exposes inherited emitter velocity from 0 to 2. A value of 1 preserves the previous behavior. Scene format 37 stores nondefault values and older scenes load with 1. New particles and bursts use the scaled velocity.

The particle Setup tab exposes an emission radius from 0 to 10000 world units. Zero preserves point emission and its random sequence. Positive radii sample uniformly within a sphere using the seeded generator. Scene format 38 stores nonzero radii and older scenes default to zero.

## Baked decals

The core can bake a projector onto a source mesh in source-local coordinates. The result preserves projected UVs, a material and an optional texture. A small normal offset reduces depth fighting. Bakes reject empty projections and invalid limits. The untextured option uses a white texture so UVs survive scene serialization. Live projection and automatic rebaking remain open.

Select an imported mesh and search Bake top decal on selected mesh in Ctrl+P. The editor bakes a small dark top-facing decal as a child mesh. It follows the source transform and supports undo. This preset can fail when no facing surface overlaps its projector. Live projection and editing the projector remain open.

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

The particle inspector Color tab provides shape, Import and Clear buttons. Import opens the PNG picker. Clear restores the procedural sprite without changing other emitter settings.

Scene.water_wave_at samples the existing WaterWaves field in each water object's local XZ coordinates. It returns transformed surface normals and depth at a supplied time. The local volume bottom remains at Y = -1. water_at continues to query the flat surface. Wave settings are supplied by the caller.

water_wave_mesh samples the same wave field into an upward-facing grid with analytic normals. The caller selects 1 to 128 segments per side. The mesh is a transient rendering result and does not retain the planar water identity.

The Windows editor can preview a selected water surface with Toggle selected water wave preview in Ctrl+P. The preview uses the scene wave field and a transient 24-segment grid. It stops on edits, undo, redo and Play. The scene retains its planar water identity and the preview settings are not saved. The default Windows water preview is translucent and does not cast a shadow.

PlaySession uses the scene wave field for water queries. Wave time advances only by successful fixed simulation ticks, including explicit paused steps. Session callers can replace the wave field without changing the scene. The runtime exposes the wave field and time for rendering integrations. Full fluid simulation remains open.

The Windows player binds the play session's wave field and simulation time to the material shader. Pausing freezes the waves and stepping advances them. The editor play preview uses a transient local wave mesh. The default surface is translucent and does not cast a shadow.

WaterSurfaceIndex snapshots water transforms for repeated queries. Rebuild the index after moving water objects or their parents. The index preserves the same hit selection as direct scene queries. Run cargo run --release -p gana_core --example water_bench for a synthetic comparison.

PlaySession caches water transforms for repeated queries. Dynamic bodies are restricted to leaf roots. If a water object is itself dynamic, queries use live scene transforms instead.

PlaySession.set_body_buoyancy can override buoyancy and drag for dynamic boxes during play. The solver samples the vertical center segment against the union of water volumes and estimates submerged height. This approximation has no fluid forces on rotation.

Scene format 41 stores optional box buoyancy settings. Older scenes load with buoyancy disabled. Linked prefab collider hashes include the settings when present. Play sessions initialize their buoyancy settings from the scene.

Select a dynamic box and use Toggle box buoyancy in Ctrl+P to enable water forces. Increase or Decrease box water density ratio changes the ratio by 0.25. Toggle box water drag switches between zero and 2 per second. These edits support undo and save with the scene.

WaterSurfaceIndex.submerged_fraction clips segments against finite water volumes and merges overlapping intervals. Vertical local segments use an exact wave height. Other segments use 16 subdivisions and bisection to approximate wave crossings. Box buoyancy uses this fraction, including when the box extends below the water volume. Narrow crossings between samples can be missed.

Windows water defaults to 0.65 opacity in the rendering pass. Explicit object material overrides retain their own opacity. Water is sorted with other transparent objects and the default surface does not cast shadows. Object-center sorting can still produce artifacts at intersections. Depth-aware refraction remains open.

The Windows water shader uses a dielectric Fresnel approximation with a 0.02 normal-incidence reflectance. Viewing angle increases the default opacity toward grazing angles. The shader uses the existing analytic sky and ground lighting. Explicit zero and full opacity remain unchanged. Screen-space reflections and depth-aware refraction remain open.

Windows water now samples a copy of the opaque viewport for screen-space refraction. Depth-aware refraction and screen-space reflections remain open.

Foreground depth rejection now falls back to the original pixel when the displaced sample is in front of the water. Refracted ray tracing and screen-space reflections remain open.

Windows water now has a bounded screen-space reflection pass over opaque depth and color. Off-screen reflections, reflection probes and production quality controls remain open.

Scene format 42 optionally stores a validated water wave field shared by the scene. Older scenes use the gentle preset. World splitting preserves the field in global scene data. Wave directions are normalized on input.

Ctrl+P provides gentle, rough and flat water presets plus wave height and speed adjustments. These controls edit the shared scene field, support undo and redo, and affect both editor preview and play. PlaySession can still override its field without changing the scene.

Third-person follow cameras sweep their collision padding as a sphere against static and moving boxes, including corners. If the starting sphere overlaps a box, the camera stays at the eye position. The play camera also sphere-sweeps terrain. The uncached camera pose helper uses a terrain ray with padding. Registered static meshes shorten the follow camera using a sphere sweep, including edge contacts. Mesh queries preserve world-space radius under nonuniform transforms and report initial surface penetration at distance zero. Authored cameras remain open.

PlaySession.spherecast_colliders queries boxes, dynamic boxes and registered mesh surfaces together, with trigger and object filters. PlaySession.spherecast_scene includes terrain as well.

PlaySession.raycast_scene returns the nearest hit across terrain, boxes and registered meshes. Terrain hits include object IDs and world-space normals and respect exclusions.

TerrainCollision.cast_sphere sweeps world-space spheres against heightfield triangles, including edges. It clips the swept segment to each expanded grid row before selecting columns. Initial surface penetration returns distance zero. A synthetic 257 by 257 flat terrain release benchmark measured 0.003 ms per short vertical query and 11.116 ms per long diagonal query on the development machine. Run it with cargo test -p gana_runtime --release terrain_sphere_cast_benchmark -- --ignored --nocapture. Results depend on hardware.

Row clipping reduced the same synthetic long diagonal benchmark from 11.116 to 0.210 ms/query. The vertical query measured 0.002 ms/query. A 300-query comparison against mesh sweeps covers uneven, rotated and scaled terrain.

A single fixed scene camera can be captured from the editor view, viewed and cleared through Ctrl+P. The runtime exposes its pose through PlaySession.scene_camera_pose. Scene format 43 stores the camera and older scenes default to none. Multiple cameras, camera animation and automatic game camera selection remain open.

The play camera can cycle from first person to third person to the authored scene camera when one is set. The runtime exposes this as CameraMode::Scene. Multiple cameras and animated camera tracks remain open.

Scene camera position and angles can be edited numerically in Ctrl+P. Angle fields use degrees.

CameraSequence encodes and decodes a versioned standalone camera file with time, position, quaternion rotation, vertical field of view and interpolation. Invalid keys and oversized files are rejected.

Ctrl+P can capture camera sequence keys from the editor view, cycle interpolation, preview the midpoint and clear the temporary sequence. Scene persistence and full playback remain open.

Use Preview camera sequence at time to scrub in seconds. Edit last camera key time and Edit last camera key field of view change the final key after validation. The viewport applies the sampled field of view.

Toggle camera sequence playback in Ctrl+P to preview the track in the editor. Playback restores the previous view on completion or when toggled off. Play mode stops the preview. The preview applies the sampled field of view and roll.

PlaySession can start a cinematic timeline, pause or seek it, drain crossed markers and stop the camera override. It advances with fixed simulation steps and holds the final pose until stopped. The full runtime pose includes roll and field of view. The Windows viewport renders position, orientation and vertical field of view.

CinematicTimeline encodes a versioned text document containing duration, UTF-8 marker names encoded as hex and an embedded camera sequence. Decoding accepts LF and CRLF and validates size, names and times. The document is limited to 32 MB.

Add cinematic marker at preview time creates a named cue on the camera track. Edit last cinematic marker name or time and Remove last cinematic marker in Ctrl+P. Marker times must stay within the camera sequence. Loading or clearing a camera sequence clears its temporary markers.

Save cinematic timeline and Load cinematic timeline in Ctrl+P use .gana-cinematic files containing the camera keys and markers. Loading validates the whole file before replacing the editor track. Standalone camera loads clear markers.

Play cinematic timeline in Ctrl+P starts a play session using the authored track. Crossed markers appear in the status line. Stop cinematic camera returns to the player camera. Stop Play ends the session. The final cinematic pose holds until the camera is stopped.

Edit last camera key roll degrees in Ctrl+P rotates the final key around its forward axis. Values from -180 to 180 degrees are accepted. The key position and forward direction remain unchanged.

Select camera key number in Ctrl+P uses a one-based index and moves the preview to that key. Edit selected camera key time, field of view or roll degrees, or remove the selected key. Time edits preserve key order and at least one key must remain.

Edit selected camera key X, Y, Z, yaw degrees or pitch degrees in Ctrl+P to adjust the selected pose. Yaw accepts -180 to 180 degrees and pitch accepts -90 to 90 degrees. Orientation edits preserve roll.

Cinematic playback emits markers at time zero on its first positive advance. Seeking emits no markers and suppresses the initial cue. Loop boundaries emit the end markers followed by the next loop's zero-time markers.

Scene format 44 preserves an optional cinematic document across scene saves and world partitioning. Runtime playback and editor binding are separate integration steps.

The runtime validates embedded cinematics on session creation and can start them on request. Automatic gameplay triggers remain open.

Editor commands bind, edit, remove and preview the scene cinematic with undo for binding changes.

Visual graphs can start the bound scene cinematic through an execution action.

Game export validates the embedded cinematic and has a scene-to-runtime graph playback round-trip test.

Individual cinematic markers can be selected, edited and removed in the editor.

The editor supports explicit cinematic duration and preview of held camera poses with late markers.

Cinematic marker crossings now drive visual graph events during fixed-step play.

Visual graphs can filter cinematic marker events by a stable name hash.

Localization catalogs support versioned serialization with bounded validation.

Scene format 45 preserves optional localization data across scene and world serialization.

UI document version 2 supports translation keys and runtime locale resolution.

Play sessions load catalogs and support live locale changes.

The editor can load and bind catalogs and assign translation keys to UI nodes.

The editor can author catalog entries, plural rules and fallback locales.

The editor can preview translated UI labels and buttons without modifying the document.

Game export validates catalogs and tests locale switching after scene reload.

Visual scripts can switch to declared catalog locales during play.

The localized_ui project template demonstrates a UI click switching a scene locale.

Plugin inspection lists commands without executing them. Invocation requires an explicit command ID.

Standalone package verification checks cross-platform path safety and manifest structure.

The editor and player can opt into local panic reports through environment settings.

Session membership enforces heartbeat and reconnect deadlines.

A bounded headless scene runner supports editor-independent simulation. Network server integration remains open.

Snapshot channels stream large replication deltas with bounded transport backpressure.

The server peer router supports externally authenticated admission and bounded UDP polling.

A loopback integration test verifies snapshot delivery and acknowledgement through the UDP server router.

Network input has a bounded codec and per-client replay and idle handling.

The runtime can advance a fixed tick from validated network input.

Single-player authority connects the input inbox to fixed simulation. Shared multiplayer world coordination remains open.

Authoritative player movement has a bounded snapshot codec.

Player prediction supports ordered snapshot reconciliation and wire-quantized input.

An end-to-end loopback test verifies single-player authority and prediction reconciliation.

A shared world coordinates multiple player inputs and snapshots. Inter-player collisions and player-specific graph interactions remain open.

Shared multiplayer ticks dispatch generic interaction events per player.

Shared player view rays can trigger object graphs and audio.

Player commands carry validated view angles for shared interaction raycasts.

The shared multiplayer server routes player commands and returns per-client snapshots in a two-client loopback test.

Remote player states have a bounded batch codec.

Remote player tracks interpolate bounded histories and ignore stale samples.

The server supports caller-selected remote player state delivery.

Remote interest rosters synchronize reliably and gate late state packets.

A deterministic 64-player test and a configurable synthetic shared-world CPU benchmark cover basic scaling.

Optional start-of-tick player collision boxes block character movement.

Dynamic collision queries are shared across player steps within each world tick.

A typed client endpoint now connects command submission, snapshot reception and remote roster updates to the shared server.

The Windows viewport caches validated world transforms for unchanged poses and hierarchy. Pose changes update affected descendants; structural changes rebuild the hierarchy.

The core can scatter weighted vegetation species in deterministic global grid regions using slope and density masks. TerrainSurfaceIndex reuses terrain transforms for repeated sampling. Scene authoring and runtime vegetation streaming remain open.

Vegetation profiles preserve scatter and distance settings. The runtime streams bounded CPU chunks around observers and selects stable distance-based subsets. Terrain changes require explicit invalidation. GPU rendering and automatic terrain invalidation remain open.

Scene format 46 saves optional vegetation profiles and runtime streams can initialize from them. Species mesh bindings and GPU submission remain open.

Scene format 47 saves validated vegetation mesh bindings and runtime render preparation can consume them. GPU submission and authoring controls remain open.

Play sessions can prepare budgeted vegetation frames from saved scene configuration and cached terrain. Graphics submission and editor authoring remain open.

Runtime vegetation supports saved density maps and brush-driven chunk invalidation. Maps are supplied separately from the scene.

Terrain normal and roughness layers now bake into material bindings for full and chunked meshes and survive scene saves. Editor controls for assigning these maps remain open.

The content catalog now indexes models, textures and audio and can validate individual sources. Runtime material mip requests have a decoded-memory budget and pinned fallbacks. GPU upload integration remains open.

The runtime can now upload budgeted material mips to OpenGL and render with coarser fallbacks. The optional streamed path is covered by a Windows GPU pixel comparison. Projected texture sizes and scheduling remain caller supplied.

Projected texture requests can now be prepared from visible static batches. The runtime supports bounded upload payloads and releases unused scene textures. Projection estimates use global UV spans and need validation on complex production meshes.

Detailed texture projection can estimate local UV gradients within a triangle budget. Runtime texture budgets can be resized after pending uploads drain, retaining the pinned fallbacks.

Indexed texture mip archives support checked, on-demand reads through a runtime source interface. Scene imports still retain their embedded decoded textures, and automatic archive caching remains open.

The optional mip cache verifies and rebuilds corrupt products. Surface streaming accepts validated source resolvers, including file-backed archives.

An optional shared worker pool can prefetch fine texture mips without blocking the caller. Root registration remains synchronous.

Screen-error terrain LOD is connected to the chunk cache and runtime world preparation. New chunk loads are budgeted and terrain is submitted with static geometry through the shared OpenGL renderer. Terrain data remains embedded in the scene, and existing chunk rebuilds are not budgeted.

Runtime terrain caches accept explicit local edit bounds for incremental rebuilds. Surface changes refresh all resident chunks.

Box sweeps now cover transformed terrain triangles and registered static meshes. The play session resolves translating boxes against the nearest scene surface. Rotating bodies, general convex contacts and continuous dynamic pairs remain open.

Play-session characters can walk, jump and step against registered static meshes. Bounded step attempts check head clearance and the landing slope.

Animated root motion can use the same play-session collision sources as character movement.

The box solver recovers shallow static penetrations and sweeps constraint corrections against static surfaces. Recovery is bounded and conflicting geometry may require a better initial placement.

The character controller recovers shallow overlaps with registered mesh walls and other scene colliders before movement.

Play-session trigger events now include character enter and exit transitions even in scenes without dynamic boxes. Collision-resolved character and dynamic box paths now also detect crossings between fixed ticks. Spawn recovery does not sweep its correction path.

Optional continuous collision detection now handles translating dynamic box pairs, including impacts after static collisions. Rotating bodies and continuous joint solving remain open.

Scene format 49 persists the optional continuous box collision setting in global world data. Play sessions apply it on startup. Older scenes retain discrete contacts. The editor control remains open.

Runtime callers can set box velocity or apply a mass-scaled linear impulse through the play session. Validation rejects invalid updates without changing the body. Continuous collision traces preserve bounce segments, and exhausted impact budgets leave the step unchanged.

Core scene tools can measure the exact encoded size of each embedded mesh and
explicitly remove unreferenced meshes with reference checks. External document
references must be protected by the caller. Editor cleanup controls, external
asset storage and scalable terrain persistence remain open.

Experimental runtime rigid boxes now support free angular motion, off-center
impulses, oriented queries and frictional contacts. A discrete test world
generates bounded contact patches and steps fixed and dynamic boxes. It is
not yet connected to scene bodies or the play-session solver. Rotational CCD
and general convex shapes remain open.

An opt-in scene adapter previews box colliders and returns dynamic poses
without changing the authoring scene. It excludes mesh and terrain collisions,
triggers and buoyancy. The default play session still uses the translational solver.
The adapter supports fixed-clock stepping and interpolated preview poses.
Frozen-orientation box and sphere sweeps are available as queries. Rotational
CCD and automatic continuous response in the rigid world remain open.
Constant-angular-velocity kinematic sweeps can estimate rotational contact.
Torque-free rotational CCD and automatic response remain open.

Bounded midpoint free-motion sweeps now estimate contact along the numerical
rigid-box trajectory. Exact rotational CCD and automatic response remain open.

Rotating sweep queries reject separated pairs using swept enclosing spheres.
A seeded comparison checks rejection against the unfiltered sweep.

Serialized-scene acceptance tests now compare physics, trigger events, graph
signals and audio across frame schedules. A 1,800-tick run checks sustained
repeatability. Broader runtime integration and production stability remain open.

The Windows player-package smoke test now exports and reloads a nonempty
physics and graph scene before launching the copied player. Clean-machine
validation and full visual parity remain open.

Headless reports now fingerprint ordered simulation events and final object
poses for repeatability checks on the same build and platform.

The headless CLI can verify repeatability with `--verify-repeat`. Full
cross-platform determinism remains unverified.

Oriented boxes now expose closest-point witnesses for separated pairs, including
edge-to-edge features. Continuous response remains open.

Free-motion sweep queries can also return a representative contact point for
future response. The discrete world still does not use continuous response.

World sweep contacts can now return a point for the earliest hit. A thin-wall
test exercises manual impulse response at that contact.

The read-only scene inspector reports terrain and generated mesh sizes
separately. The 32 MiB scene save limit and external terrain storage remain
unchanged.

Scene format 52 replaces duplicate generated terrain mesh data with a checked
heightfield reference. Terrain heights, paint and source textures remain in the
scene. Older scenes remain readable. Round-trip tests cover both formats.
External terrain storage remains open.

Scene format 53 run-encodes repeated height and paint values when it saves space.
Irregular data falls back to raw hex. A synthetic save and load benchmark covers
flat, stepped and irregular fields. The scene cap and external storage work remain.

Scene inspection reports the exact current-format resave delta and remaining
save headroom. It continues listing records when current encoding exceeds the cap.

The inspector also identifies scene-unreferenced meshes and distinguishes
source registrations. External document references require separate review.

The inspector reports texture bytes within mesh records to help locate large
embedded assets.

An opt-in terrain import API fits images to the 256-pixel layer bound using
usage-aware filtering. The editor still uses strict import.

The terrain fitting command accepts a smaller explicit size bound and rounds
scaled dimensions to the nearest pixel. Existing dimensions are kept when they
already fit.

The fitting command can preview source and output dimensions without writing a
file. Preview still decodes and validates the source image.

Scene inspection separates encoded terrain heights, paint and layer data within
each terrain record. Generated meshes remain separate.

Source reimport now rebinds vegetation references and rejects replacement of
generated terrain meshes. Terrain edits still use the heightfield workflow.

Scene inspection supports size-ranked and scene-unreferenced mesh listings.

The opt-in rigid-box scene adapter exposes linear and angular velocity and
angular impulses for dynamic bodies. It remains separate from the play solver.

Rigid-box worlds expose ordered contact patch snapshots for diagnostics, excluding
fixed/fixed pairs. These describe current overlaps rather than impulse history.
An optional contact tracker reports begin/end transitions between samples. It
cannot detect contacts that begin and end between samples.
Rigid-box diagnostics also report linear and angular kinetic energy for dynamic
bodies, excluding gravitational potential energy.
Rigid worlds expose an exact-bit state fingerprint for same-build replay checks.
It includes body properties, motion, materials and gravity.
An acceptance test reloads a serialized scene and compares rigid previews after
180 fixed ticks under two frame schedules. Cross-platform parity remains open.

The experimental rigid preview queues world-space forces and torques until the
next successful simulation tick. Step counters expose candidate pairs and solver
work. Neither capability changes the default play solver.

Experimental rigid collision masks filter solver pairs and contact snapshots.
Filtered ray and sphere queries select body membership independently of pair masks.

Rigid previews can shift origin while preserving motion, queued forces and pose
history. Runtime-wide coordinated rebasing remains open.
The rigid preview can atomically update its `WorldOrigin` frame as well.
An opt-in play-session rebase covers scene transforms, interpolation and physics
for supported scenes, including static and moving water queries. Spatial effects
and other attached systems still require coordinated handling before general
runtime rebasing can be enabled.
Particle and audio instances now support explicit shifts of their live state.
An opt-in session operation coordinates supplied particle, audio and listener
histories. Automatic integration and other spatial systems remain open.
Cinematic camera keys can shift with the session while retaining playback and
marker history. Screen-space UI and scalar graphs retain their state, and
behavior scheduling shifts its positions without resetting active actions.
Vegetation retains global site IDs and density while sampling and rendering in
the local frame. Automatic integration and production rendering remain open.
Filtered sweeps and a fixed-tick replay test cover rebased force inputs.
Rigid preview queries include oriented box overlaps and ordered multi-hit rays.

Scene reimport now reports deleted model sources without removing embedded data.
Repeated changes to an already pending indexed file trigger a fresh notification.
Affected scene reimports stream up to 1024 sources in batches of 32. Each batch
can be undone separately. Cancelling retains completed batches.
Reimport rejects models whose source or dependency fingerprints change during
conversion. Conversion uses the exact bytes fingerprinted in the background worker.
Automatic scene reimport can be enabled for changes detected by the indexed watch.
It waits for play and other reimports to finish and preserves per-batch undo.

Linked prefab sync adds children and reparents members without replacing IDs.
Conflicting local transforms require explicit resolution. Unreferenced members
can be removed when local overrides permit it. External references block removal.
Nested prefab links remain open.
Prefab capture rejects overlapping nested links unless the caller explicitly
chooses flattened capture. Applying an instance rejects external children to
avoid silently omitting them. Sync previews report changed properties and
locally preserved overrides for existing members. Nested links are still unsupported.
Prefab property comparisons now index scene components once per operation.
Model reimport rejects collisions with generated terrain mesh identities and
validates collider compatibility before replacing scene data.
The read-only `gana_prefab_inspect SCENE_OR_BUNDLE PREFAB ROOT_ID` command
reports structural and property changes. `--revert` previews replacing local
overrides and `--json` emits a versioned report. Conflicts return a nonzero exit.
An ignored synthetic test compares indexed prefab hashes with the original scan.
One Windows debug run with 2,000 objects and 1,000 boxes took 6.43 ms for the
scan and 3.37 ms for the index. Both produced identical hashes. Run
`cargo test -p gana_core --lib benchmark_prefab_component_hash_index -- --ignored --nocapture`
to repeat the measurement. Timings vary by machine and build profile.
Prefab sync can be previewed without changing the scene, including conflict checks.
Prefab audio emitters and reverb zones now survive capture, placement and linked
sync. Audio component overrides are preserved or reverted independently, and
conflicting clip IDs reject the operation atomically.
Mesh ray colliders are captured and remapped with prefabs. Linked sync preserves
their local overrides and validates mesh and box collider compatibility.
Prefab capture, placement and sync now retain editable terrain fields. Conflicting
fields with the same mesh ID are rejected without changing the destination.

Standalone terrain documents can be saved, loaded and added to a scene with
mesh identity validation. Opt-in scene bundles store terrain documents beside
a version 54 manifest, with bounded loading and fingerprint checks. The bundle
CLI packs, checks and unpacks scenes without overwriting outputs. Headless runs
accept bundle directories and match inline scene results in the integration test.
An opt-in release stress test round-trips a bundle larger than the inline cap.
Direct editor support and streaming terrain documents remain open.

World export can now store terrain-bearing cells as bundles. The background
world loader reads them and accounts for their actual serialized bytes.
An opt-in release stress test streams a cell larger than the inline scene cap.
Bundled cell saves now replace the manifest after writing new immutable terrain
documents. Old documents remain for existing readers. Concurrent writers require
external coordination. Streaming individual terrain documents within a cell
remains open.

The shared multiplayer world supports explicit respawn with input replay
protection. Client prediction and remote tracks expose discontinuity resets.
Reliable respawn notices reach owners and interested peers, with retries when
the send queue is full. Late notices snap to the latest received sample.
Input generations reject pre-respawn commands still in flight. Reconnecting
clients receive the current generation before sending new commands.

Terrain residency supports budget changes and priority-ordered pending work.
World cell installation rejects conflicting shared resources and global collision
settings before they can invalidate an assembled world snapshot.
The background loader also rejects edited cells that exceed catalog coverage
or change root ownership. Rebuild the catalog for such edits.
World cell stores can open residency sessions. Snapshot refresh preserves
unchanged selected revisions and queues changed documents for loading.

Bundle inventory now reports retained terrain revisions without deleting files.
The lit vegetation path culls transformed bounds before GPU submission. GPU
vegetation culling and per-document terrain streaming remain open.
Bundle terrain references can now be snapshotted and individual documents read
and validated on demand. Budgeted staging can assemble a complete scene without
rereading its terrain documents. Incremental runtime installation and eviction
of individual terrain documents remain open.
The world worker now checks cancellation between bounded terrain reads and
discards cancelled results. Scene decoding and installation still occur as a
complete scene.
Inline scene and manifest reads also check cancellation. Saturated worker slots
defer new requests for retry and report the deferral in streaming diagnostics.
Nonresident cells can refresh cached budget information after external edits.
The runtime can prepare opaque and depth-sorted transparent draw plans. Graphics
state and intersecting transparent surfaces remain separate concerns.
Ordered OpenGL submission now filters mixed-material meshes by range so opaque
and transparent slots use their respective passes.
Cell loading checks cancellation again after scene decoding, including bundled
cells, before returning a result. Decoding itself remains non-interruptible.
The object transparency classifier now ignores unused material slots. Its
targeted regression test passed. Workspace-wide test execution remains
unverified after automatic review blocked the build process.

The runtime has a document-level terrain residency layer with priority
admission, eviction, bounded reads and atomic cancellation. Its budget counts
serialized bytes. Integration with the world loader and scene installation
remains open.

Navigation queries and individual agents now support polygon costs and
exclusions alongside dynamic obstacles. Crowd members and behavior-host agents
can change their preferences independently. Polygons can also be assigned
persisted area IDs with per-query area costs and exclusions. A headless tool
edits a new navigation file safely. World-space boxes and slope ranges can
assign areas in bulk. Read-only previews use the same selectors, including
triangle clipping against box boundaries. Automatic semantic classification remains open.

Bounded navigation reachability queries can enumerate eligible polygons for
AI destination selection. Results respect dynamic obstacles and route costs
and report when the polygon limit truncates the search.

World streaming can optionally reuse verified terrain revisions across cell
loads with a shared serialized-byte cache budget. Cache eviction does not
unload installed scenes. Incremental installation of individual terrain
documents remains open.

Cached cells can share decoded terrain revisions when their mesh ID, document
fingerprint and serialized size match. Serialized cache admission remains
per-cell, and cancelled loads do not count as successful reuse.
Revision lookup uses an index maintained during cell replacement and eviction.

The terrain cache reports estimated decoded field storage alongside serialized
bytes. Its budget can be changed on the streaming worker before the next load,
with least-recently-used eviction when the budget shrinks.
An optional decoded-field limit also bounds retained cache entries. Oversized
cells bypass the cache and still load for their caller. Temporary decoding and
installed scene memory remain outside this cache limit.

A synthetic release benchmark compares ordinary bundle loads with terrain
cache reuse. Scene decoding avoids repeating terrain validation when the
terrain-mesh record already establishes the same identity.

Navigation meshes, obstacle sets, live agents, crowds and navigation behavior
hosts support explicit origin-frame rebinding. Runtime-wide automatic rebasing
remains open.

Visual graph inspection reports reachable and unused nodes and numeric slot
usage. Scene behavior bundle validation checks authored resource references.
The read-only `gana_graph_inspect SCENE_OR_BUNDLE [BEHAVIOR_BUNDLE]` command
reports this information and optional advisory binding findings. Full runtime
debugging and reusable functions remain open.

The graph executor supports staged stepping and bounded breakpoints, including
read-only previews against a play session. Editor debugger controls and broader
production debugging remain open.

Structured step traces report inputs, control flow and emitted signals. The
headless inspector can stop after a specified number of steps and trace start,
interaction, UI and cinematic marker events.
Read-only watches report staged data values before each step. Traces also
report changes to action targets, including explicit visibility overrides.

Use `gana_graph_inspect SCENE_OR_BUNDLE --trace-tick N --break NODE` to
inspect a simulated tick. Tick replay is limited to 10,000 ticks and starts
from default graph state. The optional behavior bundle reports binding findings.

Tiled PGM and grayscale PNG heightmaps up to 4097 samples per side can be imported into a new bundle with
`gana_terrain_import`. Shared edge heights and positions are preserved. The
single-field editor dialog retains its current limits. World partition
generation remains open.

The headless `gana_terrain_join` command exports aligned terrain objects to a
16-bit PGM and rejects gaps or inconsistent seams.

Core terrain tools now inspect and repair shared height samples and apply
world-space brushes across aligned tiles. Tests compare all four brush modes
with a single heightfield and check atomic repair. The new headless seam
command has a passing integration test on Windows. Aligned terrain groups can
calculate shared-border normals and apply them to runtime chunk rendering
through explicit configuration. Connected groups can be discovered from a
selection and checked for matching heights before activation. The headless
groups command reports connectivity and mismatches. Editor controls remain open.

Synchronized paint and paint seam repair have Rust tests and headless commands.
Workspace tests and strict Clippy passed on Windows. Offline weight-seam checks
and suite configuration have passing Python tests.

Read-only Python checks can audit terrain document fingerprints, report seam
locations and coverage gaps, compare terrain revisions and placements, and
run declared bundle checks against byte budgets. Full mesh validation and
runtime acceptance still require the engine.

The headless asset inspector reports static glTF, GLB and OBJ compatibility
notices and dependency availability. Optional in-memory conversion reports mesh
counts and bounds without writing scene or cache products.
The inspector can emit a versioned JSON report for automated checks.

Deterministic PGM fixture generation now covers ridge, basin, saddle and
stepped maps. Offline verification checks corpus hashes, sampling metadata
and optional regeneration from the seed. Importing those fixtures through
the engine remains a separate acceptance step.

Offline checks now compare layer map definitions and estimate tile-local
normal differences. Terrain suites can enforce a normal-angle tolerance, and
bundle comparisons can flag increases in seam or coverage metrics. These
checks do not establish rendered normal continuity.

Play sessions can rebase using the character's current position and the supplied
origin threshold, with an effects-coordinated variant. A fixed-tick test compares
movement and interpolation across repeated shifts. The shared OpenGL world path
can prepare and submit ordered opaque and transparent passes with terrain.
CPU tests cover the combined plan and sorting. The Windows runtime tone-map
smoke test also checks a transparent foreground pixel and restored GL state.
Broader visual acceptance remains open. Automatic scheduling remains opt-in.
The standalone streamed window schedules character-based rebases. Headless and
other hosts can coordinate them explicitly with their spatial effects.

The Windows GPU tone-map smoke test compares ordered mixed-material rendering
with full textures, streamed mips and projection-coordinated mips. Runtime
tests cover projection budget deduplication and pass restoration failures.
These checks cover the shared path and do not establish full editor/runtime
visual parity.

The ordered world renderer can coordinate projected mip uploads with terrain
and static geometry. The Windows GPU smoke test compares a textured transparent
world frame against the full-texture path. Upload budgets must permit fallback
mips for newly visible textures.

The world mip path accepts external providers. GPU smoke coverage injects a
failure after one registration and verifies a successful retry.

GPU smoke coverage also exercises a zero-upload frame and confirms that
rendering is deferred until the queued fallbacks have been installed.

Mip demand counters distinguish exact CPU residency, waiting requests and
quarantined source failures. GPU uploads have their own queue. Tests cover
failure, retry, residency and frame reset.

The world mip path supports opt-in exclusive visible retention. GPU smoke
coverage uses a small pinned budget to verify that old textures can be
released before registering the next world. Shared streams retain resources.

World rendering reports released texture sources. Runtime tests cover
combined draw and texture cleanup failures.

A synthetic Windows debug benchmark traversed 100k triangle slots 50 times
in 664 ms using a set and 800 ns using the cached slice on one local run.
This measures slot lookup only. Run `benchmark_cached_material_slots` with
`--ignored --nocapture` in the core library tests to repeat it.

Opt-in visible mesh retention frees cached buffers outside the draw plan.
A GPU smoke test checks that separate opaque and transparent meshes reuse
their buffers across consecutive frames.

GPU smoke coverage checks that an ordered mesh budget failure occurs before
render state changes and that a retry reuses the successful upload. Separate
opaque and transparent meshes also verify per-pass upload accounting.

Retained mesh synchronization tests verify that an invalid request leaves
existing buffers intact and that requested meshes survive retention.

GPU smoke coverage increases the mesh budget after a failed ordered upload,
reuses the prior successful buffer, then trims and lowers the budget.

The shared OpenGL material path can opt into clustered point and spot lights.
A Windows GPU smoke test compares clustered and uniform shading, checks
more than four overlapping lights and verifies the outside-grid fallback.
The editor does not enable this path automatically. Grid management and
local shadows remain open.

Clustered lights can update existing GPU buffers for equal-size payloads.
Tests cover size rejection, device failure and retry. GPU smoke coverage
checks updated lighting through the shared material program.

A camera-centered grid helper keeps the layout stable within a cell and
rejects unrepresentable coordinates. Automatic renderer scheduling remains open.

The shared material program now offers opt-in camera-grid preparation.
GPU smoke tests cover reuse, shading-only updates, grid movement and recovery.
The editor and player still need to choose when to enable this path.

Camera-grid preparation enforces the payload budget during grid construction.
Tests cover exact budget boundaries and oversized dimensions.

Camera light preparation reports grid occupancy and peak cell density.
A synthetic CPU benchmark compares grid rebuilding with record refresh.

The experimental rigid-box solver can opt into heightfield triangle contacts.
Tests cover rotated boxes, transformed terrain, landing, restitution, masks
and fixed-clock failure handling. Terrain contact counters are available.
General rigid shapes, mesh contacts and continuous collision remain open.

Opt-in terrain sweeps prevent tested fast translating boxes from tunneling.
The scene preview supports the same path with a fixed clock. Rotation and
box-to-box continuous collision remain open.

Rigid-box terrain contacts are reused for unchanged poses and refreshed
after box-pair position corrections. A regression test covers this path.

Terrain sweep statistics expose rotation fallbacks, budget exhaustion
and contact query refreshes for runtime diagnostics.

Scene previews aggregate rigid solver counters across fixed steps, including
terrain sweep diagnostics. Frame failure preserves the clock and preview.

Static mesh queries support oriented rigid-box contacts and fixed-rotation
sweeps using the same surface calculations as heightfields.

Rigid-box previews can resolve and sweep against static mesh triangles
and heightfields together. Fixed-frame statistics distinguish mesh and
terrain work. Rotational CCD and general rigid shapes remain open.

Rigid contact transitions can include static mesh and terrain overlaps.
Sampling is atomic on query failure and excludes transient sweep-only hits.

Multi-surface correction handles independent contact planes at corners.

A synthetic release benchmark measures static mesh contact and sweep
queries. Production scene measurements remain open.

Rigid previews can update a reusable render snapshot with interpolated
poses. Invalid layouts leave the snapshot unchanged.

A fixed-frame helper commits rigid simulation and render pose updates
together after validating the render snapshot layout.

Bound rigid preview updates reuse object indices and report changed IDs.
Layout changes require rebinding.

Bound frame advancement reports changed IDs and rolls back on stale
bindings, allowing callers to invalidate renderer caches selectively.

The opt-in rigid headless runner verifies saved scenes through fixed-step
physics and bound pose updates. CLI repeat checks and explicit mesh surface
selection are tested. This remains an experimental path outside PlaySession.

The standard gameplay headless CLI supports JSON reports and saved fingerprint
comparisons for same-build regression checks. A changed fingerprint fails the command.

Rigid headless runs optionally sample post-step contact transitions and include
their counts in reports and their ordered identities in replay fingerprints.

The runtime offers opt-in third-person follow-distance smoothing. It retracts
immediately on obstruction and eases back out after clearance.

Read-only rigid debug snapshots expose body, terrain and mesh contact geometry
and kinetic energy. Use --debug-contacts LIMIT with the rigid headless CLI to
inspect the final state. Constraint diagnostics remain open.

Runtime-only distance joints can be added, removed and inspected in play sessions.
Diagnostics report signed length error and axial speed. Authored joints and
angular constraints remain open.

Box constraint correction passes are configurable from one to 32, with four
as the default. A chain regression test and an opt-in synthetic benchmark
cover accuracy and cost.

World traversal routes can enforce peak serialized and estimated resident-byte
limits. Reports identify each failing stop and metric. Limits are opt-in.

The read-only asset audit can validate skinned glTF and GLB nodes with
--characters. It reports per-node import failures and rig and morph counts.

Dynamic box distance limits support bounded center separation.
Tests cover free motion, both boundaries, inward velocity and body removal.
Authored limits now persist in scenes and can be created, edited and removed
from the inspector. Angular joints remain open.

Mixed glTF and GLB scenes are checked per static node when the static importer
rejects a skinned scene. Reports include mesh bounds and individual errors.
Character bounds use mesh space and static bounds include scene transforms.

World traversal routes can enforce max_stop_elapsed_ms. The measurement includes
movement, settling and optional snapshot validation. Limits depend on hardware
and current machine load.

Use max_cell_load_ms to catch individual streaming stalls at each stop.
The report identifies the cell and retains the peak even after it leaves the
rolling percentile window. Stops with no completed loads do not violate it.
Use max_cell_reloads to bound repeated cell installations across a route.

Box distance limits now persist in scene and terrain bundles and load into
play sessions. Same-cell world exports retain them. Cross-cell limits and
prefab capture are rejected. The headless CLI reports peak error and can
enforce an error budget. The experimental rigid preview now loads and solves
these limits and exposes a headless error budget. Authored collision masks
survive scene and world-cell serialization and drive rigid preview contacts.
The translational play solver honors masks for box pairs in discrete and
continuous simulation. Prefab capture, placement and linked synchronization
preserve filters and their collider overrides. Terrain, mesh and character
queries retain their existing behavior. Angular joints remain open.

The editor binds selected scene meshes to vegetation species and exposes
scene-wide placement, detail and species parameters on terrain. Profile edits
support undo and save with the scene. The standalone player renders the
generated vegetation. The editor now streams and renders a frustum-culled viewport
preview, refreshing when the terrain or profile changes. Density painting is
saved with the scene and invalidates affected vegetation chunks. Vegetation
shadow casting now includes cutout vegetation in the editor and standalone player.
The player uses a camera-local directional shadow map and reuses it for
unchanged views and casters. Cascades, distant coverage and separate
static and dynamic shadow maps remain open.

The asset registry can drive transactional model reimports for scene sources
with matching project-relative paths. The read-only reimport planner supports
in-memory verification for glTF, GLB and OBJ. The editor can apply watched
changes in bounded batches and refresh indexed dependencies in the background.
The headless all-or-nothing transaction and editor batch application have
different rollback boundaries. Registry saving remains explicit.

Asset watches optionally hash bounded file contents to detect edits that
preserve size and timestamp. Metadata polling remains the default.

Rigid headless runs report the peak total kinetic energy, its tick and the
highest-energy dynamic body at that tick. Use --max-kinetic-energy to enforce
an optional budget. Energy excludes gravitational potential, so falling bodies
can legitimately gain kinetic energy.
Distance limits support one fixed anchor and one dynamic body in the rigid
world, authored scenes and play sessions. Anchors follow scene hierarchy
transforms and origin shifts. Two fixed anchors are rejected.

## Offline terrain regression suites

Terrain suite entries can compare a bundle with a local baseline, enforce
referenced and retained byte growth limits, and reject terrain revision or
placement changes. Optional baseline seam comparisons flag increases in seam
and coverage metrics. Optional channel comparisons describe height, paint and
layer changes in revised documents. Retained document counts and bounded seam findings are
available in the report. These read-only checks do not validate complete
runtime behavior.

V1-04, V1-05 and V1-25 support grouped static glTF, GLB and OBJ section reimport in the
dependency-directed editor workflow and read-only CLI verification. Generated
section bundles retain source links. Source fingerprints guard registry refresh,
and incompatible section counts leave the scene unchanged. OBJ sectioning
preserves smoothing across boundaries. On-demand source paging remains open
under the production bottleneck audit.

V1-04 and V1-23 now support verified mesh document reuse across streamed world
cells. Asset bundle export externalizes meshes and terrain, and the editor and
player use a bounded mesh cache. Source conversion paging and aggregate GPU
residency remain open. The production audit tracks these independently.

V1-11 and V1-27 now include player draw-plan mesh retention, frame-protected
texture eviction and a GPU payload estimate in world preview. Aggregate
budget enforcement, driver memory measurement and hardware validation remain open.

V1-11 and V1-27 rendering paths use compact terrain snapshots with draw-plan
assets and HLOD proxies. Public preparation retains full-scene compatibility.
The production audit records the synthetic CPU timing and remaining work.

V1-07 and V1-27 include an opt-in Windows player clustered lighting path and
uniform selection diagnostics. Native smoke tests cover a six-light cell.
Hardware profiling and local shadows remain open.

V1-11 and V1-27 include player frame profiling for CPU and GPU rendering,
wall time, main-thread residency and upload submissions. World streaming also
reports worker queue and execution latency. Hardware qualification and memory
pressure measurements remain open under B18. Shadow and vegetation GPU
intervals are captured independently by the player profiler.

V1-07 and V1-27 use a 32-texel shadow camera grid for nearby map reuse.
The player profiler reports shadow CPU time and cache reuse. The dense scene
traverse reused 61 of 180 maps on RTX 4070. Cascades and streamed-world shadow
qualification remain open under B17.

V1-09 and V1-27 share terrain build budgets across new chunks, edits,
border normals and LOD changes. The [bottleneck audit](production-bottleneck-audit.md)
records the synthetic rebuild benchmark and remaining surface and seam costs.

Terrain seam refreshes reuse unchanged connected groups and detect replaced
heightfield storage. Surface baking and large individual seam groups still need
bounded scheduling and workload qualification.

Terrain instances and height-only edits now reuse validated surface bakes with
matching paint and layer inputs.

Surface texture baking now advances under a per-prepare row budget in the
player. Shared-border normal calculation also advances under a sample budget.
Normal-map publication shares immutable samples with render caches. Terrain
texture hashing and weight generation advance with the surface row budget.
Seam setup shares pair discovery with layout validation. Normal updates rebuild
only affected resident chunks. Remaining setup and publication work still need
profiling and bounded scheduling where measurements justify it.
Seam setup now reuses resolved terrain assets, and height-only snapshots retain
in-flight work across paint edits. Equal border results avoid chunk rebuilds.
Frame-budgeted terrain also limits seam layout pair checks across groups.
Changed-border comparisons now share a per-prepare coordinate budget.
Seam segment finalization now shares a touching-pair budget across groups.
Placement and grid alignment now share a per-prepare tile budget.
Input capture, sorting and initial buffer allocation remain synchronous.

Seam finalization allocates neighbor lists on demand for touching tiles.
Input capture now shares a tile budget across groups. Alignment buffer allocation
remains synchronous.

Alignment now orders tiles incrementally with a heap. Initial buffer allocation
remains synchronous.

Shared-normal conversion now uses a per-prepare tile budget across groups.
Unchanged group entries are retained during final installation.

Unchanged seam refreshes now avoid temporary selection allocations. Selection
checks and final changed-entry installation still scan synchronously.

Density edits now compare tracked regions between related snapshots. Dense vegetation generation and visibility prioritization remain under B11 review.

Vegetation selection now reuses stationary results and bounds nearest-chunk ranking for one observer. Dense generation and rendering remain under B11 review.

Vegetation scatter now reuses neighboring site samples. Dense rendering remains under B11 review.

Dense vegetation batches now reject clearly off-screen instances before constructing transforms. GPU and full-scene profiling remain under B11 review.

Player profiling now exposes vegetation CPU and GPU intervals. Dense-world and hardware qualification remain open under B11.

Dense stationary vegetation now reuses unchanged culled batches within a CPU cache budget. Moving-view and larger-world qualification remain open.

Scene profiling now supports repeatable moving-camera captures. The dense moving reference test passes on RTX 4070. Streamed-world and larger-scene qualification remain open under B11.

The default Scene sidebar places Details below the outline. Local lights are selectable and editable there. Content opens on request.

The editor previews and imports tiled heightmaps with editable sampling. Seam sculpting, collision and scene reload have focused coverage. Representative streamed traversal qualification remains open under V1-09.

World partitioning preserves virtual material bindings with each referenced mesh.
Vegetation bindings remain in the global scene. Resident snapshots deduplicate
shared channels and reject conflicts. A disk-backed world test checks bindings
after streaming between cells.

The editor world export and portable world export command now copy and verify
virtual texture products before publishing the world directory. The Windows
world preview and streamed player prepare virtual materials on a worker and
install GPU resources incrementally. Known manifests retain their page cache
across cell changes. New manifests require a registry rebuild. Sustained
traversal and GPU qualification remain open under V1-04 and V1-11.

Streamed gameplay now refreshes local reflection captures after relevant cells
settle, including after an origin shift. Reflection captures include
frustum-culled vegetation after incremental preparation. Multiple probes
and representative GPU timing remain open.

The Windows editor now previews authored reflection probes in the viewport.
Scene edits invalidate the atlas, and capture waits for edits to settle.
Camera movement reuses the capture.

Windows gameplay refreshes local reflections for moving bodies, kinematic
objects and graph visibility changes. Sampling and capture frequency are
bounded. Runtime rendering now resolves implicit cubes consistently with the
editor. Multiple probes and representative GPU timing remain open.

Reflection captures now use GPU GGX prefiltering across source
faces. Matching targets are reused on refresh. Non-power-of-two captures use the next lower power-of-two filtered atlas. Multiple probes and representative GPU timing remain open.

Reflection captures now render one face per frame in the Windows editor and player. The player retains the published atlas until a replacement is complete. Filtering advances one mip level per frame after capture. Editor edits restart the candidate after the settling delay. Gameplay faces may reflect different simulation times.

GGX filtering now advances one mip level per editor or player update. The shared capture API also accepts an explicit mip budget for synchronous callers. The finished atlas is published after the final level.

The Windows player alternates published and retired reflection targets. When no other owner retains the retired target, the next refresh reuses its atlas, material program, sky program and terrain preparation cache. The editor retains its terrain preparation cache across capture steps. Changing settings or retaining an old target causes a fresh allocation.

The Windows player refreshes local reflections when scene lighting changes, at most once every two seconds after a completed capture. Each capture freezes its directional and environment lighting across faces. The previous atlas remains available until filtering completes. Local lights and moving geometry can still vary between faces.

Windows reflection captures also snapshot point and spot lights. Changes trigger the same two-second refresh cooldown as global lighting. Each face selects visible lights from the snapshot, while the published atlas stays available. Moving geometry may still differ between faces.

Gameplay reflection captures now retain a scene snapshot and visibility mask across faces. Motion tracking uses the capture-start baseline so changes during capture can trigger a later refresh. Scene snapshots retain shared mesh and terrain storage, with additional scene metadata and object storage during capture.

Runtime visibility now refits dense changes bottom-up and tracks a surface-area cost for the bounding hierarchy. It rebuilds when normalized cost exceeds 1.5 times the original build cost. This is a heuristic, and representative frame-time qualification remains open under R01.

Visibility traversal now accepts fully enclosed BVH subtrees without testing every leaf bound. Invalid bounds remain conservative. Focused classification tests cover inside, intersecting, outside and invalid bounds. Representative R01 timing qualification remains open.

Runtime render batches now reuse the scene world-transform cache across frames. Pose edits recompose affected descendants and layout changes rebuild the cache. Scenes without LOD chains bypass per-object distance selection and LOD history.

Runtime visibility reuses immutable transform snapshots and still checks mesh bindings and bounds. Static batching indexes larger asset catalogs, groups terrain IDs for lookup and transfers instance storage into output batches. Upload tracking shares unchanged snapshots while preserving transactional updates and device recovery.

World partitions store large bounds in a sparse set when expanding cell references would be expensive. Queries combine indexed cells with exact sparse-bound tests. Catalog and index documents no longer enforce fixed item, reference or byte ceilings.

Large world bounds use a lazy bounding hierarchy for spatial queries. Index and catalog records stream through buffered file IO with atomic replacement on successful writes. The decoded indexes remain resident.

World index refresh preserves unchanged entries and refits moved large bounds. The editor reuses its export index across scene edits and rebuilds when cell size changes.

Editor world-index refresh retains local bounds and composed transforms. Unchanged objects reuse their world bounds and only changed entries update the index. The cache is opt-in for other callers.

The Windows player now orders opaque and transparent world geometry in all
regular, HLOD and virtual-texture paths. Water uses view-dependent opacity.
Depth-aware refraction, shoreline interaction and representative GPU timing
remain open under R06.

The Windows player now captures opaque color and depth for water refraction,
absorption, approximate shore foam and screen-space reflections. The reflection
path has a configurable trace budget and environment fallback. Representative
GPU qualification and moving-camera visual review remain open under R06.

Editor terrain seam previews now process normal generation in bounded steps.
The T01 and T03 goals still require representative large-world visual and
performance qualification.

Terrain seam alignment budgets bounds-tree insertion, query traversal and pair
emission across updates in the editor and runtime, including dense overlaps.

Editor terrain neighbor discovery now uses a bounds hierarchy for placement
changes. The T01 large-world qualification remains open.

Large editor terrain placement changes now use cancellable background neighbor
discovery. Scene scanning and representative T01 qualification remain open.

Idle editor terrain frames reuse input bindings and avoid rebuilding scene
lookup maps. Large-scene viewport qualification remains open under T01.

Editor sculpt previews reuse terrain neighbor indices when mesh replacements
preserve the grid. T01 qualification remains open.

Terrain brushes now restrict sample traversal to their intersecting grid
intervals. T01 and T04 representative editing qualification remains open.

Terrain mesh construction skips temporary face normals when vertex normals
are supplied. Full terrain editing and GPU upload costs still require
representative qualification under T01 and T04.

Terrain paint edits reuse verified grid geometry when heights are unchanged.
Layer baking and asset hashing remain part of the edit path under T04.
Terrain meshes now reuse their geometry hash during asset identification.
Surface hashing and representative edit qualification remain open under T04.
Untextured terrain paint baking now reuses repeated weight conversions.
Textured terrain color baking uses a quantization table for sRGB conversion.
Layered color baking also retains wrapped sampling coordinates across rows.
Normal and roughness bakes now reuse the same coordinate sampling. T04
representative editing qualification remains open.
Layered terrain bakes share precomputed paint-weight grid coordinates.
Roughness baking samples only its required source channel under T04.
Terrain surface edits share immutable mesh geometry across asset versions.
Complete editor frame and GPU upload qualification remain open under T04.
Canonical terrain snapshots now avoid repeated geometry validation on surface
edits. External meshes retain validation and changed heights trigger rebuilds.
Immutable mesh content IDs are cached across asset validation, with mutation
invalidation. First identification and GPU upload costs remain open under T04.
Terrain surface versions share matching canonical UV layouts. Layout changes
rebuild coordinates and external UV assignments remain validated.
Single-material terrain versions share triangle material slots. General material
assignments retain validation under T04.
The editor packs complete-normal meshes using direct indices. GPU transfer and
representative frame latency still require qualification under T04.
Character preview updates reuse the index buffer for shared indexed topology.
GPU transfer timing remains open under T04.
Animated mesh poses defer geometry hashing and face shading until requested.
Inactive morphs now skin directly from bind data without intermediate arrays.
Sparse active morphs are applied during skinning, with dense targets retaining
the sequential evaluation path.
Rigid single-joint vertices now use direct CPU skinning, with weighted vertices
retaining general evaluation.
Single-joint animation sampling now uses a validated per-joint channel index.

T04 now includes a Windows terrain frame profile for active and inactive brush
workflows. Larger editor tiles reduce the measured synthetic post-paint frame cost.
Representative scene and hardware qualification remains open.

The editor reuses indexed GPU buffers across surface revisions with shared
vertex inputs. The terrain profile reports reuse counts. T04 remains open for
changed texture uploads and representative scene and hardware qualification.

T04 now includes terrain texture allocation reuse, changed base rectangle uploads
and cancellation of obsolete mip jobs. GL readback covers mip correctness.
Continuous painting latency and representative hardware qualification remain open.

T04 now publishes edited terrain base texels while matching mips are prepared.
The synthetic profile recorded 24 live base updates across 24 strokes. Temporary
base-only sampling and representative hardware latency still need qualification.

T04 preserves mip sampling during painting for small power-of-two terrain bakes
using localized CPU filtering and GPU uploads. Full-filter comparisons and GL
revision readback pass. Larger and non-power-of-two textures retain background
preparation. Representative hardware qualification remains open.
