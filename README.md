# Gana

Gana is an open-source game engine built in Rust for realistic open-world games.

![Gana](docs/assets/gana.gif)

## Status

[![Gana progress](docs/status-badges.svg)](https://abhisheknaugan.github.io/Gana/progress.html)

[![Gana feature status map](docs/status-map.svg)](https://abhisheknaugan.github.io/Gana/progress.html)

## Why Gana?

Gana is being built for creators who want to build beautiful, massive worlds with approachable tools. The goal is to bring realistic graphics, scalable performance and visual game development together in one open-source engine.

## What makes it special?

**Open-world focus** - terrain and scene tools are designed around realistic environments.<br>
**Performance first** - instancing, caching and visibility culling reduce rendering overhead in the Windows preview.<br>
**Visual editing** - sculpt terrain, paint texture layers, adjust lighting and edit scenes with undo.<br>
**Rust foundation** - memory safety and low-level control for engine development.<br>
**Open source** - explore the engine, contribute tools and shape its direction.

## Performance

A local Windows synthetic traversal of 144 cells with four built-in cubes per cell measured 159.5 ms elapsed, 21.7 us p95 update time and 639 us p95 load latency. The timed interval excludes bundle generation and rendering. [Traversal benchmark details](docs/architecture.md#world-streaming-measurements)

In two local synthetic runs with 1,024 repeated meshes, instanced rendering measured 0.84–0.88 ms versus 3.40–3.53 ms for individual rendering. These were GPU-synchronized Windows preview frames with shadows disabled on NVIDIA OpenGL 4.6. Results vary with hardware and scene complexity. [Benchmark details](docs/architecture.md#instanced-preview) A synthetic terrain query test also measured 55.3 us cached versus 141.30 ms uncached for 1000 repeated queries with 1000 unrelated objects, excluding cache construction. [Terrain query details](docs/architecture.md#cached-terrain-queries)

A synthetic 64-group HLOD bake measured 3.50-3.65 ms with a shared validation plan versus 6.41-6.58 ms with repeated validation on a local Windows run. [Benchmark details](docs/architecture.md#hlod-bake-plan-benchmark)

Two synthetic Windows release runs measured 0.315-0.352 ms for direct rendering and 0.354-0.380 ms for full-resolution FXAA low. These synchronized frames used a small smoke scene on NVIDIA OpenGL 4.6 and do not represent production workloads. [Post-processing benchmark details](docs/architecture.md#viewport-quality-benchmark)

A local synthetic Windows release run measured 0.380 ms with viewport diagnostics off and 0.469 ms on, including the overlay and GPU synchronization. Results depend on the scene and hardware. [Diagnostics benchmark details](docs/architecture.md#viewport-diagnostics)

A repeatable mixed-scene benchmark measured overview synchronized frame medians of 2.393 and 2.437 ms in two local Windows release runs on NVIDIA OpenGL 4.6. Results are synthetic and hardware-specific. [Profiling details](docs/architecture.md#mixed-scene-viewport-profiling)

A synthetic wall scene measured 1.100 ms with editor occlusion off and 0.725 ms on in a local Windows release run. Results depend on scene layout and hardware. [Occlusion details](docs/architecture.md#viewport-visibility)

A Windows editor contact-shading preview is available through command search. It is session-only and uses screen-space depth. [Preview details](docs/architecture.md#viewport-contact-shading)

A synthetic 10,000-object Windows release benchmark measured 1.27-1.37 ms for a selected particle snapshot versus 1.93-2.06 ms with a scene copy. The scene contained no mesh assets. [Benchmark details](docs/architecture.md#particle-preview-snapshot-benchmark)

## Where we're headed

[Getting started and documentation](https://abhisheknaugan.github.io/Gana/guide.html)

The Windows viewport now supports editable sky and ground lighting, roughness-dependent environment reflections and an optional sky background alongside scene-editable HDR bloom, FXAA, render scaling, static OBJ import with surface maps, glTF surface maps and optional GPU timing diagnostics. The editor supports project asset indexing, background reimport and nested HLOD proxy baking alongside terrain walking, audio zone editing, dynamic boxes and visual graphs in play mode. World bundles can be explored in a streaming preview, and imported characters can be played in the animation preview. Runtime foundations now include navigation, spatial audio and network replication. We're working toward integrating these systems into complete production workflows. The [roadmap](docs/roadmap.md) tracks what is planned and what is ready today.

The Windows editor's Audio inspector exposes WAV attachment, playback settings and spatial distances. Scene audio authoring remains in development.

The particle runtime provides seeded CPU emitters with stop, resume and restart controls, conservative bounds and optional camera-depth ordering. Scene integration remains in development.

Scene format 38 stores optional soft particle sprites, inherited velocity and emission radius alongside emitter settings. The runtime can play scene particle emitters from their world transforms. Windows play renders camera-facing particle quads. The FX inspector exposes setup, motion and color settings with validation and undo. Full visual authoring and production GPU particles remain in development.

Run the streamed gameplay integration scenario with `cargo test -p gana_runtime --test streamed_gameplay`.

Projected decals can be baked into local-space meshes with material and texture bindings. Live projection remains in development.

The Windows preview blends materials with alpha below one and preserves base-color texture alpha for textured decals. Transparent objects use object-level sorting and do not cast directional shadows.
