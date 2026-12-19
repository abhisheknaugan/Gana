# Open-source component survey

Research date -- 19 December 2026

This is a candidate list for Gana, not a list of dependencies already integrated. The survey covers reusable libraries, tools and reference engines. It is a broad search of relevant repositories, not an exhaustive inventory of GitHub. No performance claims below are based on Gana benchmarks yet.

## How to read the list

- **Evaluate early** -- a good candidate for a small integration test when its milestone starts.
- **Evaluate later** -- useful after the relevant system exists.
- **Reference** -- study techniques or offline workflows before deciding whether to port or integrate.
- **Optional** -- keep outside the default runtime until a game needs it.

Licenses listed are the upstream project licenses found in repository metadata or license files. Check the exact revision, submodules, dependencies, assets and distribution terms before importing code. Preserve copyright and license notices. Dual licenses generally allow choosing one option for the covered code.

## Window, editor and core

| Repository | License | Role and tradeoff | Direction |
| --- | --- | --- | --- |
| [winit](https://github.com/rust-windowing/winit) | Apache-2.0 / MIT | Native windows and input. Rust library, no renderer included. | Evaluate early |
| [wgpu](https://github.com/gfx-rs/wgpu) | Apache-2.0 / MIT | GPU API for the viewport and renderer. Rendering quality and costs remain our responsibility. | Evaluate early |
| [egui](https://github.com/emilk/egui) | Apache-2.0 / MIT | Rust editor panels and controls. Limit repainting when idle and test high-DPI usability. | Evaluate early |
| [glam](https://github.com/bitshifter/glam-rs) | Apache-2.0 / MIT | Vector, matrix and quaternion math. Use consistent coordinate conventions. | Evaluate early |
| [hecs](https://github.com/Ralith/hecs) | Apache-2.0 / MIT | Entity-component storage. Compare with a small scene store before committing to an ECS. | Evaluate early |
| [slotmap](https://github.com/orlp/slotmap) | Zlib | Generational handles for in-memory objects. Persistent asset IDs need a separate format. | Evaluate early |
| [Serde](https://github.com/serde-rs/serde) | Apache-2.0 / MIT | Serialization framework. Define and version Gana's scene format ourselves. | Evaluate early |
| [notify](https://github.com/notify-rs/notify) | Apache-2.0 / MIT | File change notifications for asset reimport. Debounce repeated events. | Evaluate early |
| [Rayon](https://github.com/rayon-rs/rayon) | Apache-2.0 / MIT | CPU data parallelism for offline conversion and suitable jobs. Avoid competing thread pools. | Evaluate early |
| [Crossbeam](https://github.com/crossbeam-rs/crossbeam) | Apache-2.0 / MIT | Concurrent data structures and channels. Bound queues and test shutdown. | Evaluate early |
| [tracing](https://github.com/tokio-rs/tracing) | MIT | Structured diagnostics and timing spans. Control runtime overhead. | Evaluate early |
| [Tracy](https://github.com/wolfpld/tracy) | BSD-3-Clause | CPU/GPU profiling and frame analysis. Add instrumentation where supported; keep it optional in releases. | Evaluate early |

## Assets and rendering

| Repository | License | Role and tradeoff | Direction |
| --- | --- | --- | --- |
| [glTF Rust](https://github.com/gltf-rs/gltf) | Apache-2.0 / MIT | Read glTF and GLB scenes. Add Gana's conversion and validation rules. | Evaluate early |
| [glTF Validator](https://github.com/KhronosGroup/glTF-Validator) | Apache-2.0 | Offline validation of imported glTF assets. Dart tooling, not a runtime dependency. | Evaluate early |
| [meshoptimizer](https://github.com/zeux/meshoptimizer) | MIT | Mesh simplification, cache optimization and compression. C++ tools or bindings can reduce geometry work. | Evaluate early |
| [meshopt-rs](https://github.com/yzsolt/meshopt-rs) | MIT | Pure Rust port of many meshoptimizer operations. Compare feature coverage and performance with upstream. | Evaluate early |
| [Basis Universal](https://github.com/BinomialLLC/basis_universal) | Apache-2.0 for core encoder | Texture compression and transcoding. Encode offline where possible and measure texture quality and load time. | Evaluate later |
| [KTX Software](https://github.com/KhronosGroup/KTX-Software) | Apache-2.0 with file-specific notices | KTX2 texture containers and tools. Review bundled components separately. | Evaluate later |
| [Filament](https://github.com/google/filament) | Apache-2.0 | C++ physically based renderer. Study material and lighting design; it is a renderer, not a drop-in wgpu module. | Reference |
| [Precomputed atmospheric scattering](https://github.com/ebruneton/precomputed_atmospheric_scattering) | BSD-3-Clause | Reference implementation for sky scattering. Adapt shaders and budget lookup tables. | Reference |
| [FidelityFX SDK](https://github.com/GPUOpen-LibrariesAndSDKs/FidelityFX-SDK) | Review per component | Optional upscaling and rendering techniques. Check API support, license and GPU cost for each effect. | Optional |

## Landscape and world building

| Repository | License | Role and tradeoff | Direction |
| --- | --- | --- | --- |
| [Terrain3D](https://github.com/TokisanGames/Terrain3D) | MIT | Heightmap terrain, sculpting, painting and foliage for Godot. Port selected algorithms and tools; Godot integration does not transfer directly. | Reference |
| [FastNoiseLite](https://github.com/Auburn/FastNoiseLite) | MIT | Procedural noise for terrain and placement. Noise alone does not create convincing landscapes. | Evaluate later |
| [Godot Voxel Tools](https://github.com/Zylann/godot_voxel) | MIT | Editable volumes, chunking and smooth voxel LOD. Godot-specific code; consider for caves after heightfields. | Optional |
| [OpenVDB](https://github.com/AcademySoftwareFoundation/openvdb) | Apache-2.0 | Sparse volumetric data and tools. Consider for offline processing; a full runtime integration can be substantial. | Optional |
| [ez-tree](https://github.com/dgreenheck/ez-tree) | MIT | Procedural tree generation in JavaScript and Three.js. Study generation or produce assets offline. | Reference |
| [Terra](https://github.com/fintelia/terra) | Apache-2.0 | Large-scale Rust terrain rendering research. GitHub is archived and points to Codeberg. Its data streaming design is worth studying. | Reference |

Gana still needs its own world partitioning, asynchronous loading, asset residency, persistent changes and traversal budgets. Terrain libraries cover only part of that work.

## Physics, animation and navigation

| Repository | License | Role and tradeoff | Direction |
| --- | --- | --- | --- |
| [Rapier](https://github.com/dimforge/rapier) | Apache-2.0 | Rust rigid-body physics and collision. First candidate for a small playable scene. | Evaluate later |
| [Parry](https://github.com/dimforge/parry) | Apache-2.0 | Rust geometry and collision queries used by Rapier. Evaluate separately only if needed. | Evaluate later |
| [Jolt Physics](https://github.com/jrouwe/JoltPhysics) | MIT | Multithreaded C++ physics. Compare representative scenes with Rapier; bindings or a C interface add integration work. | Evaluate later |
| [ozz-animation](https://github.com/guillaumeblanc/ozz-animation) | MIT | C++ skeletal animation runtime and offline conversion tools. Renderer independent. | Evaluate later |
| [ozz-animation-rs](https://github.com/SlimeYummy/ozz-animation-rs) | MPL-2.0 | Rust runtime based on ozz, with upstream toolchain for content. Review file-level license obligations and compatibility. | Evaluate later |
| [Recast and Detour](https://github.com/recastnavigation/recastnavigation) | Zlib | Navigation mesh generation and path queries, with crowd support. C++ integration or a tested port is needed. | Evaluate later |

## Audio, effects and visual authoring

| Repository | License | Role and tradeoff | Direction |
| --- | --- | --- | --- |
| [Kira](https://github.com/tesselode/kira) | Apache-2.0 / MIT | Game audio mixing, scheduling and spatial playback. Measure voice counts and CPU usage. | Evaluate later |
| [CPAL](https://github.com/RustAudio/cpal) | Apache-2.0 / MIT | Low-level audio device input and output. Check backend requirements with the chosen audio library. | Evaluate later |
| [Steam Audio](https://github.com/ValveSoftware/steam-audio) | Apache-2.0 for core | Spatial acoustics and propagation. CPU simulation also costs time; use budgets and optional integration. | Optional |
| [Effekseer](https://github.com/effekseer/Effekseer) | MIT for main project | Particle editor and runtime. Review separate tool and graphics runtime licenses and adapt the renderer interface. | Evaluate later |
| [egui-snarl](https://github.com/zakarumych/egui-snarl) | Apache-2.0 / MIT | Node graph widgets for egui. Supplies editing UI, not Gana's graph execution or type system. | Evaluate later |
| [petgraph](https://github.com/petgraph/petgraph) | Apache-2.0 / MIT | Graph data structures and algorithms. Evaluate for validation; execution semantics remain ours. | Evaluate later |
| [Taffy](https://github.com/DioxusLabs/taffy) | MIT | Rust UI layout calculations. Rendering, text, input and widgets still need integration. | Evaluate later |

## Multiplayer and reference engines

| Repository | License | Role and tradeoff | Direction |
| --- | --- | --- | --- |
| [Renet](https://github.com/lucaspoffo/renet) | Apache-2.0 / MIT | Rust client/server networking library. Gana still needs replication, authority and prediction policies. | Optional |
| [Godot](https://github.com/godotengine/godot) | MIT | Reference for editor workflows, scene management and platform integration. Avoid importing the entire engine. | Reference |
| [Bevy](https://github.com/bevyengine/bevy) | Apache-2.0 / MIT | Rust reference for ECS, scheduling, rendering and asset workflows. Evaluate individual crates independently. | Reference |
| [Open 3D Engine](https://github.com/o3de/o3de) | Apache-2.0 for engine | Reference for large-world tooling and production architecture. Review third-party notices separately. | Reference |

## Recommended order

1. Test winit, wgpu and egui together in a native window. Add glam, scene storage and tracing as needed.
2. Build a small editable scene with selection, transforms and save/load. Evaluate glTF import and mesh optimization next.
3. Compare Rapier and Jolt on the same physics scenes before selecting a default.
4. Prototype heightmap terrain and measure visibility, streaming and memory use before adding optional voxel terrain.
5. Build Gana's typed visual graph runtime around a node editor widget. Add animation, navigation, audio and effects as their milestones arrive.

## Performance and integration checks

A library being written in Rust or described as optimized does not establish its cost in Gana. Realistic real-time 3D still uses the GPU. Favor offline asset processing, culling, level of detail, instancing and bounded streaming. Moving work to the CPU can create a different bottleneck.

For each candidate, record the pinned revision, license, supported platforms, build cost and integration effort. Benchmark a fixed scene on target hardware with the feature enabled and disabled. Track CPU and GPU frame times, frame-time spikes, RAM, VRAM, loading latency and visual quality. Test shutdown, cancellation and repeated loading. Retain a fallback when a feature exceeds its budget.

Use upstream code as a baseline for improvement. Explore Gana-specific changes where measurements or usability tests reveal a problem. Compare the change with the baseline, document the result and keep the simpler implementation when an experiment shows no benefit.

No upstream code has been incorporated as part of this survey.
