# Gana version one scope

## Release goal

Gana 1.0 is a usable, open-source, Rust-first engine for creating, testing and shipping realistic 3D open-world games. A small team should be able to build a playable world, iterate on imported content, author gameplay visually, diagnose problems and deliver a standalone build. The editor is the normal authoring surface. The runtime and dedicated server run independently of it.

This is a target contract. The current implementation and verified checks are recorded in the [roadmap](roadmap.md) and [progress dashboard](https://abhisheknaugan.github.io/Gana/progress.html). A listed requirement does not establish that it ships today. Version one is complete only when the release gates below pass on the supported targets.

## Product boundaries

- The primary target is desktop 3D open-world games, including single-player and optional authoritative multiplayer. 2D UI and overlays support these games.
- The Windows editor is a first-class authoring target. Windows, Linux and macOS desktop runtimes and Linux dedicated servers are release validation targets. Native editor ports to Linux and macOS remain future work until their interaction and graphics paths are validated.
- Use Rust for engine-owned systems. Narrow native integrations are acceptable with documented licenses, platform support, safety boundaries and measured trade-offs.
- Runtime modules remain optional where possible. Projects that do not use networking, editor tooling or expensive rendering features should not pay their full cost.
- The scope covers supported workflows and interchange formats. New importers, backends and tools can be added through documented extension points.

## Required workflows

Every row is a release target. Each requires editor access where appropriate, runtime behavior, persistence and automated regression coverage. The acceptance examples describe minimum end-to-end evidence.

| ID | Area | Version-one deliverable | Acceptance evidence |
| --- | --- | --- | --- |
| V1-01 | Projects and workspace | Create, open, switch and recover projects. Project settings, templates, recent projects, local preferences and portable paths | Open a fresh project from a clean installation, change settings, restart and recover an interrupted save |
| V1-02 | Editor shell | Custom window frame, DPI-aware layout, split and tab docking, independent panels, saved layouts, keyboard navigation, search, context menus and undo | Complete scene and asset tasks using mouse and keyboard at multiple DPI scales. Restore a customized layout |
| V1-03 | Scene authoring | Hierarchy, multi-selection, transforms, snapping, parenting, duplication, visibility, references, prefabs and overrides | Edit a nested prefab, reimport its source, undo and redo changes, save and reopen without losing references |
| V1-04 | Content pipeline | Searchable typed browser, thumbnails or previews, import settings, dependency tracking, stable IDs, reimport, relinking, cache, cooking and independently stored asset products | Update a source asset without breaking scene references or silently discarding overrides. Report missing dependencies |
| V1-05 | Interchange | glTF/GLB and OBJ/MTL models, PBR images, WAV and compressed audio, HDR environment maps and high-precision heightmaps. Evaluate FBX against reference projects | Import documented supported variants, preview them, place or assign them, then package and run them. Reject unsupported variants clearly |
| V1-06 | Materials | Editable physically based materials, texture roles, color spaces, instances and reusable parameters. Visual material authoring with shader validation | Change a shared material and an instance, inspect the result in editor and runtime, and retain both after reload |
| V1-07 | Rendering | Modern raster rendering, PBR, directional and local lights, shadows, environment lighting, exposure, tone mapping, antialiasing, scalable quality and capture | Compare editor and standalone reference scenes, inspect GPU timings and run quality presets on target hardware |
| V1-08 | World appearance | Sky, clouds, fog, day and night, weather transitions, water, decals, particles and vegetation response | Author a changing outdoor scene with water, weather and foliage. Verify the same settings in the exported game |
| V1-09 | Terrain | Heightfield creation and tiled import, sculpt and paint, layer blending, collision, LOD, seams, roads or path integration and foliage placement | Import a multi-tile heightmap, edit across a seam, save, stream and traverse it with matching collision |
| V1-10 | Vegetation | Species assets, brush and procedural placement, exclusion masks, density and scale variation, instancing and distance detail | Paint and regenerate a seeded forest, edit exclusions and measure visible instances and memory during travel |
| V1-11 | Large worlds | Partitioned authoring, background streaming, bounded residency, origin management, HLOD, world layers, persistent changes and coordinated resource residency | Traverse a reference world at walking and vehicle speeds without broken references, unbounded memory or lost changes |
| V1-12 | Physics | Static and dynamic collision shapes, rigid bodies, triggers, queries, constraints, character movement, collision filtering and debugging | Run a character through terrain and moving obstacles, operate a constrained object, and inspect contacts in play |
| V1-13 | Characters | Skeletal import, animation clips, blend spaces or equivalent blending, state machines, root motion, retargeting and basic IK | Import and retarget a character, author locomotion and interaction, then play it in the standalone build |
| V1-14 | Gameplay | Input actions, cameras, component lifecycle, events, timers, interaction, reusable gameplay components and data-driven configuration | Build a playable third-person interaction loop with remappable input and persistent scene transitions |
| V1-15 | Visual scripting | Typed graphs, per-object and reusable functions, variables, events, flow control, validation, breakpoints and live inspection | Create and debug a reusable gameplay interaction without Rust code, then run it in a packaged game |
| V1-16 | AI and navigation | Tiled navigation, path queries, dynamic obstacles, behavior authoring, perception and debug visualization | Agents navigate across streamed tiles, react to an obstacle and expose behavior state for inspection |
| V1-17 | Audio | Spatial and nonspatial playback, attenuation, buses, mixing, looping, environmental zones, preview and resource limits | Author music, dialogue and spatial effects, change bus levels and verify playback in a standalone scene |
| V1-18 | Effects | Reusable particle effects, decals, parameter editing, bounds and budgets, scene placement and runtime triggering | Author and trigger a weather or impact effect, inspect costs and verify it survives packaging |
| V1-19 | Game UI | Visual layout, anchors, scaling, text, input focus, controller navigation, localization and reusable widgets | Build a HUD, pause menu and settings screen that work at different resolutions with keyboard and controller |
| V1-20 | Cinematics | Timeline, cameras, animation and audio tracks, events, playback control and runtime handoff | Author a cutscene, scrub it in the editor, play and skip it in the game, and restore player control |
| V1-21 | Persistence | Versioned saves, stable world and entity identity, migrations, recovery and explicit supported state | Save during play, reload after restart and recover a damaged save from a backup without partial state changes |
| V1-22 | Networking | Optional authoritative server, replication, interpolation, prediction and reconciliation, session lifecycle, reconnect and diagnostics | Run a dedicated server and at least eight reference clients under latency and loss, then verify authority and recovery |
| V1-23 | Runtime and extensibility | Independent player and server, versioned scene and asset formats, documented Rust APIs, plugin boundaries and capability reporting | Build an extension against the public API and run a packaged game without editor dependencies |
| V1-24 | Developer tooling | Rust integration, documented public APIs, command-line project operations, extension examples, validation and automated builds | Create a custom gameplay component and run its tests and build from a clean checkout |
| V1-25 | Team workflows | Source-control-friendly files, deterministic asset IDs, external change detection, conflict guidance, batch operations and build automation | Merge independent scene edits, reimport a changed source and reproduce a build from a clean checkout |
| V1-26 | Localization and input | Translation catalogs, fallback and plural handling, Unicode text, keyboard and gamepad bindings, platform input discovery | Switch language and bindings in a packaged game and verify UI focus and saved preferences |
| V1-27 | Diagnostics | Structured logs, CPU and GPU timings, memory and streaming inspection, resource pressure reporting, crash reports, safe recovery and reproducible bug reports | Diagnose an injected load failure and frame spike using recorded evidence and recover the project |
| V1-28 | Shipping | Configurable build profiles, dependency cooking, clean packages, versioned manifests, license notices, signing hooks and command-line builds | Produce and launch a package on a clean target machine without source files or the editor |
| V1-29 | Accessibility | Scalable text and UI, keyboard focus, configurable shortcuts, high contrast options, input remapping and clear errors | Complete core tasks with keyboard-only navigation and verify readable controls at supported scales |

## Interchange policy

Formats are evaluated by workflow. A supported extension alone does not imply support for every codec, material feature or scene construct. Maintain an import compatibility matrix with accepted variants, limits, dependency handling, previews, reimport behavior and runtime results. Keep source files separate from cooked products.

Require reliable glTF/GLB, OBJ/MTL, PNG/JPEG/TGA, WAV and 16-bit grayscale PNG or PGM heightmap workflows. Provide an HDR environment-map path and at least one compressed format for long audio, with documented runtime cooking and memory behavior. Evaluate FBX for production demand, licensing and maintenance, then either support it or document a tested conversion route. Evaluate GPU texture containers for deployment. USD, Alembic, MaterialX and direct DCC project files are extension candidates when reference projects justify them. Document conversion paths and unsupported features.

## Quality and performance gates

- Establish a reproducible reference world with terrain, dense vegetation, interiors, animated characters, water, lighting, UI and audio. Include scripted traversal and a separate multiplayer scenario.
- Use a documented Windows desktop baseline of a six-core CPU, 16 GB RAM, SSD and an 8 GB discrete GPU in the RTX 3060 class. Target 1080p at 60 frames per second on the baseline quality preset. Report CPU and GPU frame times, p95 and p99, peak RAM and VRAM, loading stalls and quality settings.
- Validate a 10 km by 10 km tiled reference world and traversal at walking and vehicle speeds. Set explicit memory and streaming budgets from measured baseline runs, then enforce them in regression checks. Record hardware and workload with each result.
- Run native runtime smoke tests on each supported desktop OS, server tests on Linux, and interactive editor tests on Windows. Define and publish platform-specific performance baselines before declaring each target supported.
- Exercise network tests with simulated latency, jitter, packet loss and reconnects. Record the test profile and verify server authority under invalid client input.
- Test corrupt inputs, missing dependencies, interrupted writes, version migration, cancellation and shutdown. Preserve prior valid data on failure.
- Verify editor and runtime parity using the same authored assets and settings. Visual reference captures require review alongside automated checks.

The hardware and world dimensions are initial release targets. Baseline measurements may justify a documented revision. Performance is not established until measured on the named machines.

## Delivery sequence

- **1. Contracts and foundations** - stabilize IDs, formats, runtime boundaries, target hardware and reference projects. Establish release evidence and migration policies.
- **2. Authoring and content** - deliver project management, complete workspace interactions, asset import and reimport, scene editing and material workflows.
- **3. Rendering and world** - establish the production raster backend, visual reference scenes, terrain, vegetation, streaming and world budgets.
- **4. Gameplay and simulation** - integrate physics, characters, input, navigation, audio, effects and persistence into playable runtime sessions.
- **5. Visual creation** - complete reusable scripting, material, animation and UI authoring, debugging and cinematic workflows.
- **6. Networking and delivery** - validate optional multiplayer, headless servers, cooking, clean packaging, diagnostics and team workflows.
- **7. Release qualification** - run the full platform matrix, performance and recovery gates. Build and ship the open-world showcase using normal editor and runtime workflows.

Work can overlap when dependencies allow. Track each deliverable by its V1 ID with an owner area, acceptance evidence and known limitations. Keep checklist progress separate from release readiness. The IDs identify release requirements and do not assert implementation status. The [roadmap](roadmap.md) retains the detailed implementation history and individual checks.

## Release evidence

Version one requires a standalone open-world showcase with a playable loop, a streamed environment, animated characters, AI, audio, UI, save and reload, and a separate multiplayer test scene. Reproduce its build from a clean checkout and run it outside the editor on the target platforms. Record performance, installation and recovery results, license notices, known limitations and migration notes.

No release claim is made from API presence, a preview-only control or a passing unit test alone. A capability is ready when its supported authoring path, runtime behavior, persistence, tests and documentation are verified together.

## Tracking and maintenance

The [release gate catalog](v1-release.json) records acceptance gates and target-specific evidence. The [checklist routing](v1-check-routing.json) connects existing subsystem checks to related V1 requirements. These links provide context and do not automatically verify a release gate. Follow the [progress workflow](progress-workflows.md) when changing scope, implementation or evidence.

## Reference workflows

These references inform workflow design and provide useful comparisons. Gana retains its own architecture and licensing requirements.

- [Unreal cooking and packaging](https://dev.epicgames.com/documentation/en-us/unreal-engine/build-operations-cooking-packaging-deploying-and-running-projects-in-unreal-engine)
- [Unreal world partition](https://dev.epicgames.com/documentation/en-us/unreal-engine/world-partition-in-unreal-engine)
- [Godot 3D asset import](https://docs.godotengine.org/en/stable/tutorials/assets_pipeline/importing_3d_scenes/index.html)
- [Godot project exporting](https://docs.godotengine.org/en/stable/tutorials/export/exporting_projects.html)
